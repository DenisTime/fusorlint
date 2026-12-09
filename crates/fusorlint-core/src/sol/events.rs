//! `sol/event-without-view`.
//!
//! For each `emit E(args)` in a function a client can call, the rule is silent
//! when it cannot tell, and fires only when all of these hold:
//! - the contract is a plain `contract` (not an interface, library or abstract);
//! - the function body has no assembly;
//! - the event has at least one argument;
//! - no argument mentions a name that the function stores (assigns to storage
//!   or to a target rooted in a call such as `_s().value`, pushes, deletes,
//!   passes to an internal call, to a library or contract called by name, or
//!   to a `using` library on a state variable that is not a contract or an
//!   address), a name that may be storage (anything not declared in the
//!   function and not `msg`, `block`, `tx` and the like), or a local derived
//!   from one; a memory copy that is changed and written back counts;
//! - no argument holds a call whose result is unknown; a value from
//!   `try ... returns (v)` is a plain local, neither storage nor unknown;
//! - neither the contract nor a base of it in the same file has a public state
//!   variable or a public view or pure function whose camel-case words hold
//!   the words of the event's stem (its name less a leading or trailing
//!   "Set", "Updated" style word), each word compared in lower case without a
//!   past tense or plural ending.

use super::{finding, range, EVENT};
use crate::{Finding, LineIndex};
use solang_parser::pt::{
    ContractDefinition, ContractPart, ContractTy, Expression, FunctionAttribute,
    FunctionDefinition, FunctionTy, Loc, Mutability, SourceUnit, SourceUnitPart, Statement,
    StorageLocation, VariableAttribute, Visibility,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// Names that are never storage of the contract.
const GLOBALS: [&str; 8] = ["msg", "block", "tx", "this", "super", "abi", "now", "type"];

/// Calls whose result is a plain function of their arguments.
const BUILTINS: [&str; 10] = [
    "require",
    "assert",
    "keccak256",
    "sha256",
    "ripemd160",
    "ecrecover",
    "addmod",
    "mulmod",
    "blockhash",
    "gasleft",
];

/// Words dropped from the start or the end of an event's name.
const AFFIXES: [&str; 11] = [
    "set", "update", "updated", "change", "changed", "log", "new", "added", "removed", "created",
    "deleted",
];

/// The words of an event's name that a getter would be named after, each
/// in the form `name_words` gives: `ValueSet` gives `value`, `Deposited`
/// gives `deposit`, `ClaimsVerified` gives `claim verify`.
fn stem(event: &str) -> Vec<String> {
    let mut words = camel_words(event);
    while words.first().is_some_and(|w| AFFIXES.contains(&w.as_str())) {
        words.remove(0);
    }
    while words.last().is_some_and(|w| AFFIXES.contains(&w.as_str())) {
        words.pop();
    }
    words.iter().map(|w| plain_word(w)).collect()
}

/// The camel-case words of a name, lower case, without a past tense or a
/// plural ending: `depositsOf` gives `deposit of`.
fn name_words(name: &str) -> Vec<String> {
    camel_words(name).iter().map(|w| plain_word(w)).collect()
}

fn plain_word(word: &str) -> String {
    let word = present(word);
    match word.strip_suffix('s') {
        Some(one) if word.len() > 3 && !one.ends_with('s') => one.to_string(),
        _ => word,
    }
}

/// Whether the stem's words appear, in order and next to each other, among
/// the words of a name. A stem shorter than three letters matches nothing.
fn named_after(name: &[String], stem: &[String]) -> bool {
    !stem.is_empty() && stem.concat().len() >= 3 && name.windows(stem.len()).any(|w| w == stem)
}

/// Splits `OwnershipTransferred` or `NFTMinted` into lower-case words.
fn camel_words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| chars[j]);
        let next = chars.get(i + 1);
        let boundary = c.is_uppercase()
            && prev.is_some_and(|p| {
                p.is_lowercase()
                    || p.is_ascii_digit()
                    || (p.is_uppercase() && next.is_some_and(|n| n.is_lowercase()))
            });
        if (boundary || c == '_') && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        if c != '_' {
            word.extend(c.to_lowercase());
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Drops a past tense ending: `deposited` gives `deposit`, `transferred`
/// gives `transfer`, `verified` gives `verify`.
fn present(word: &str) -> String {
    if word.len() <= 4 {
        return word.to_string();
    }
    if let Some(base) = word.strip_suffix("ied") {
        return format!("{base}y");
    }
    let Some(base) = word.strip_suffix("ed") else {
        return word.to_string();
    };
    let b = base.as_bytes();
    let doubled = b.len() >= 2 && b[b.len() - 1] == b[b.len() - 2];
    let vowel = |c: u8| b"aeiou".contains(&c);
    if doubled && !vowel(b[b.len() - 1]) {
        base[..base.len() - 1].to_string()
    } else {
        base.to_string()
    }
}

fn event_without_view_finding(
    path: &Path,
    lines: &LineIndex,
    at: (usize, usize),
    event: &str,
    contract: &str,
) -> Finding {
    finding(
        EVENT,
        path,
        lines,
        at,
        format!(
            "{contract} emits {event}, but none of its data is kept in storage here and no \
             public variable or view function of {contract} is named after it; a client that \
             cannot query logs may have no way to read this data back."
        ),
        "Keep the data in storage as well and expose it through a view function or a public \
         variable.",
    )
}

pub(super) fn events_without_view(
    path: &Path,
    src: &str,
    lines: &LineIndex,
    unit: &SourceUnit,
    out: &mut Vec<Finding>,
) {
    let contracts: BTreeMap<&str, &ContractDefinition> = unit
        .0
        .iter()
        .filter_map(|part| match part {
            SourceUnitPart::ContractDefinition(c) => c.name.as_ref().map(|n| (&*n.name, &**c)),
            _ => None,
        })
        .collect();
    let file = FileTypes::of(src, unit);
    for part in &unit.0 {
        let SourceUnitPart::ContractDefinition(contract) = part else {
            continue;
        };
        let Some(name) = &contract.name else {
            continue;
        };
        if !matches!(contract.ty, ContractTy::Contract(_)) {
            continue;
        }
        let lineage = lineage(contract, &contracts);
        let readable = readable_names(&lineage);
        let state = state_types(src, &lineage);
        for part in &contract.parts {
            let ContractPart::FunctionDefinition(f) = part else {
                continue;
            };
            if !callable_from_outside(f) {
                continue;
            }
            let Some(body) = &f.body else {
                continue;
            };
            let facts = Facts::gather(f, body, &state, &file);
            if facts.assembly {
                continue;
            }
            for emit in &facts.emits {
                if emit.args.is_empty() || emit.args.iter().any(|a| facts.unsure(a)) {
                    continue;
                }
                let stem = stem(&emit.event);
                if readable.iter().any(|n| named_after(n, &stem)) {
                    continue;
                }
                out.push(event_without_view_finding(
                    path,
                    lines,
                    emit.at,
                    &emit.event,
                    &name.name,
                ));
            }
        }
    }
}

/// The contract and its bases defined in the same file, each once.
fn lineage<'a>(
    contract: &'a ContractDefinition,
    contracts: &BTreeMap<&str, &'a ContractDefinition>,
) -> Vec<&'a ContractDefinition> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut todo = vec![contract];
    while let Some(c) = todo.pop() {
        let key = c.name.as_ref().map_or("", |n| n.name.as_str());
        if !seen.insert(key) {
            continue;
        }
        out.push(c);
        for base in &c.base {
            if let Some(last) = base.name.identifiers.last() {
                if let Some(b) = contracts.get(last.name.as_str()) {
                    todo.push(b);
                }
            }
        }
    }
    out
}

/// The words (see `name_words`) of the names of public state variables and
/// of view or pure functions a client can call.
fn readable_names(lineage: &[&ContractDefinition]) -> Vec<Vec<String>> {
    let mut names = Vec::new();
    for part in lineage.iter().flat_map(|c| &c.parts) {
        match part {
            ContractPart::VariableDefinition(v) => {
                let public = v
                    .attrs
                    .iter()
                    .any(|a| matches!(a, VariableAttribute::Visibility(Visibility::Public(_))));
                if let (true, Some(n)) = (public, &v.name) {
                    names.push(name_words(&n.name));
                }
            }
            ContractPart::FunctionDefinition(f) => {
                let reads = f.attributes.iter().any(|a| {
                    matches!(
                        a,
                        FunctionAttribute::Mutability(
                            Mutability::View(_) | Mutability::Pure(_) | Mutability::Constant(_)
                        )
                    )
                });
                if let (true, true, Some(n)) = (reads, outside(f), &f.name) {
                    names.push(name_words(&n.name));
                }
            }
            _ => {}
        }
    }
    names
}

/// State variables of the lineage, each with the text of its type.
fn state_types(src: &str, lineage: &[&ContractDefinition]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for part in lineage.iter().flat_map(|c| &c.parts) {
        if let ContractPart::VariableDefinition(v) = part {
            if let Some(n) = &v.name {
                out.insert(n.name.clone(), type_text(src, &v.ty));
            }
        }
    }
    out
}

/// The text of a type with its white space removed; `*` for `using X for *`.
fn type_text(src: &str, ty: &Expression) -> String {
    let (start, end) = range(&expression_loc(ty));
    src.get(start..end)
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn expression_loc(e: &Expression) -> Loc {
    use solang_parser::helpers::CodeLocation;
    e.loc()
}

/// What the file says about type names.
struct FileTypes {
    /// The types named by `using ... for T`; `*` for `using ... for *`.
    usings: BTreeSet<String>,
    /// Contracts, interfaces and libraries defined in the file.
    contracts: BTreeSet<String>,
    /// Structs, enums and user-defined value types defined in the file.
    data: BTreeSet<String>,
}

impl FileTypes {
    fn of(src: &str, unit: &SourceUnit) -> Self {
        let mut contracts = BTreeSet::new();
        let mut data = BTreeSet::new();
        for part in &unit.0 {
            match part {
                SourceUnitPart::ContractDefinition(c) => {
                    contracts.extend(c.name.as_ref().map(|n| n.name.clone()));
                    for part in &c.parts {
                        data.extend(data_type_name(part).map(str::to_string));
                    }
                }
                SourceUnitPart::StructDefinition(d) => {
                    data.extend(d.name.as_ref().map(|n| n.name.clone()))
                }
                SourceUnitPart::EnumDefinition(d) => {
                    data.extend(d.name.as_ref().map(|n| n.name.clone()))
                }
                SourceUnitPart::TypeDefinition(d) => {
                    data.insert(d.name.name.clone());
                }
                _ => {}
            }
        }
        FileTypes {
            usings: using_targets(src, unit),
            contracts,
            data,
        }
    }

    /// Whether a type (as `type_text` gives it) is an address, or a
    /// contract or interface type: one defined in this file, or a plain
    /// imported name in the `IName` style of interfaces.
    fn is_contract_type(&self, ty: &str) -> bool {
        if ty == "address" || ty == "addresspayable" || self.contracts.contains(ty) {
            return true;
        }
        let mut chars = ty.chars();
        let plain = ty.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        plain
            && !self.data.contains(ty)
            && chars.next() == Some('I')
            && chars.next().is_some_and(|c| c.is_ascii_uppercase())
    }
}

fn data_type_name(part: &ContractPart) -> Option<&str> {
    match part {
        ContractPart::StructDefinition(d) => d.name.as_ref().map(|n| n.name.as_str()),
        ContractPart::EnumDefinition(d) => d.name.as_ref().map(|n| n.name.as_str()),
        ContractPart::TypeDefinition(d) => Some(&d.name.name),
        _ => None,
    }
}

/// The types named by `using ... for T` anywhere in the file.
fn using_targets(src: &str, unit: &SourceUnit) -> BTreeSet<String> {
    let file = unit.0.iter().filter_map(|p| match p {
        SourceUnitPart::Using(u) => Some(&**u),
        _ => None,
    });
    let inner = unit
        .0
        .iter()
        .filter_map(|p| match p {
            SourceUnitPart::ContractDefinition(c) => Some(&c.parts),
            _ => None,
        })
        .flatten()
        .filter_map(|p| match p {
            ContractPart::Using(u) => Some(&**u),
            _ => None,
        });
    file.chain(inner)
        .map(|u| match &u.ty {
            Some(ty) => type_text(src, ty),
            None => "*".to_string(),
        })
        .collect()
}

/// Whether a client can call the function: public, external or with no
/// visibility, or a constructor, `fallback` or `receive`. Modifiers and
/// internal or private functions are judged by their callers, which this
/// heuristic does not follow.
fn callable_from_outside(f: &FunctionDefinition) -> bool {
    match f.ty {
        FunctionTy::Constructor | FunctionTy::Fallback | FunctionTy::Receive => true,
        FunctionTy::Function => outside(f),
        FunctionTy::Modifier => false,
    }
}

fn outside(f: &FunctionDefinition) -> bool {
    !f.attributes.iter().any(|a| {
        matches!(
            a,
            FunctionAttribute::Visibility(Visibility::Internal(_) | Visibility::Private(_))
        )
    })
}

struct Emit<'a> {
    at: (usize, usize),
    event: String,
    args: Vec<&'a Expression>,
}

/// What one function body does, as far as the heuristic needs it.
struct Facts<'a> {
    /// Parameters, return values and locals.
    locals: BTreeSet<String>,
    /// Locals declared `storage`.
    storage_locals: BTreeSet<String>,
    /// Names that end up in storage, or may.
    stored: BTreeSet<String>,
    /// Values given to locals: (local, value).
    defs: Vec<(String, &'a Expression)>,
    /// Locals whose value may come from storage or from an unknown call.
    from_storage: BTreeSet<String>,
    emits: Vec<Emit<'a>>,
    assembly: bool,
}

impl<'a> Facts<'a> {
    fn gather(
        f: &'a FunctionDefinition,
        body: &'a Statement,
        state: &BTreeMap<String, String>,
        file: &FileTypes,
    ) -> Self {
        let mut facts = Facts {
            locals: BTreeSet::new(),
            storage_locals: BTreeSet::new(),
            stored: BTreeSet::new(),
            defs: Vec::new(),
            from_storage: BTreeSet::new(),
            emits: Vec::new(),
            assembly: false,
        };
        for (_, p) in f.params.iter().chain(&f.returns) {
            if let Some(p) = p {
                if let Some(n) = &p.name {
                    facts.locals.insert(n.name.clone());
                    if matches!(p.storage, Some(StorageLocation::Storage(_))) {
                        facts.storage_locals.insert(n.name.clone());
                    }
                }
            }
        }
        declare(body, &mut facts);
        let mut walker = Walker {
            facts: &mut facts,
            state,
            file,
        };
        walker.statement(body);
        facts.settle();
        facts
    }

    /// A name that may be storage of the contract.
    fn is_storage(&self, name: &str) -> bool {
        self.storage_locals.contains(name)
            || (!self.locals.contains(name) && !GLOBALS.contains(&name))
    }

    /// Grows `stored` and `from_storage` through the values given to locals,
    /// each to the least sets that hold:
    /// - a stored local stores every name that flows into a value it is
    ///   given;
    /// - a local given a value that holds an unknown call, or that a name
    ///   flows into which may be storage or may come from storage, may come
    ///   from storage.
    ///
    /// Each value is read once, and each name followed once, when it joins
    /// a set: the time grows with the size of the function, not with the
    /// length of a chain of locals times the number of values.
    fn settle(&mut self) {
        #[cfg(test)]
        let by_rounds = (self.defs.len() <= 400).then(|| self.settled_by_rounds());
        // Each value given to a local: the local, the names that flow into
        // the value, whether it holds an unknown call.
        let values: Vec<(&str, BTreeSet<String>, bool)> = self
            .defs
            .iter()
            .map(|(local, value)| (local.as_str(), flow_idents(value), flow_unknown_call(value)))
            .collect();
        let mut given_to: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut flows_into: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, (local, names, _)) in values.iter().enumerate() {
            given_to.entry(local).or_default().push(i);
            for n in names {
                flows_into.entry(n.as_str()).or_default().push(i);
            }
        }

        let mut queue: Vec<String> = self.stored.iter().cloned().collect();
        while let Some(name) = queue.pop() {
            for &i in given_to.get(name.as_str()).into_iter().flatten() {
                for n in &values[i].1 {
                    if self.stored.insert(n.clone()) {
                        queue.push(n.clone());
                    }
                }
            }
        }

        let mut queue: Vec<&str> = Vec::new();
        for (local, names, call) in &values {
            let from_storage = *call
                || names
                    .iter()
                    .any(|n| self.is_storage(n) || self.from_storage.contains(n));
            if from_storage && self.from_storage.insert(local.to_string()) {
                queue.push(local);
            }
        }
        while let Some(name) = queue.pop() {
            for &i in flows_into.get(name).into_iter().flatten() {
                let local = values[i].0;
                if self.from_storage.insert(local.to_string()) {
                    queue.push(local);
                }
            }
        }

        #[cfg(test)]
        if let Some((stored, from_storage)) = by_rounds {
            assert_eq!(self.stored, stored, "stored");
            assert_eq!(self.from_storage, from_storage, "from storage");
        }
    }

    /// The sets [`Facts::settle`] gives, grown a round at a time over all
    /// the values until nothing changes, as the rule first did: kept for the
    /// tests, which check that both give the same sets.
    #[cfg(test)]
    fn settled_by_rounds(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut stored = self.stored.clone();
        let mut from_storage = self.from_storage.clone();
        loop {
            let mut changed = false;
            for (local, value) in &self.defs {
                if stored.contains(local) {
                    for n in flow_idents(value) {
                        changed |= stored.insert(n);
                    }
                }
                if !from_storage.contains(local)
                    && (flow_unknown_call(value)
                        || flow_idents(value)
                            .iter()
                            .any(|n| self.is_storage(n) || from_storage.contains(n)))
                {
                    from_storage.insert(local.clone());
                    changed = true;
                }
            }
            if !changed {
                return (stored, from_storage);
            }
        }
    }

    /// Whether the heuristic cannot say that this argument's data is lost.
    fn unsure(&self, arg: &Expression) -> bool {
        unknown_call(arg)
            || idents(arg).iter().any(|n| {
                self.stored.contains(n) || self.is_storage(n) || self.from_storage.contains(n)
            })
    }
}

/// Collects the names of locals declared anywhere in a body.
fn declare(stmt: &Statement, facts: &mut Facts) {
    let add = |name: &str, storage: bool, facts: &mut Facts| {
        facts.locals.insert(name.to_string());
        if storage {
            facts.storage_locals.insert(name.to_string());
        }
    };
    match stmt {
        Statement::VariableDefinition(_, decl, _) => {
            if let Some(n) = &decl.name {
                let storage = matches!(decl.storage, Some(StorageLocation::Storage(_)));
                add(&n.name, storage, facts);
            }
        }
        Statement::Expression(_, Expression::Assign(_, lhs, _)) => {
            if let Expression::List(_, params) = &**lhs {
                for p in params.iter().filter_map(|(_, p)| p.as_ref()) {
                    if let Some(n) = &p.name {
                        let storage = matches!(p.storage, Some(StorageLocation::Storage(_)));
                        add(&n.name, storage, facts);
                    }
                }
            }
        }
        Statement::Try(_, _, returns, catches) => {
            if let Some((params, body)) = returns {
                for p in params.iter().filter_map(|(_, p)| p.as_ref()) {
                    if let Some(n) = &p.name {
                        add(&n.name, false, facts);
                    }
                }
                declare(body, facts);
            }
            for c in catches {
                let (param, body) = match c {
                    solang_parser::pt::CatchClause::Simple(_, p, body) => (p.as_ref(), body),
                    solang_parser::pt::CatchClause::Named(_, _, p, body) => (Some(p), body),
                };
                if let Some(n) = param.and_then(|p| p.name.as_ref()) {
                    add(&n.name, false, facts);
                }
                declare(body, facts);
            }
        }
        _ => {}
    }
    for child in child_statements(stmt) {
        declare(child, facts);
    }
}

/// Statements nested directly in a statement (not those of a `try`, which
/// `declare` and the walker handle themselves).
fn child_statements(stmt: &Statement) -> Vec<&Statement> {
    match stmt {
        Statement::Block { statements, .. } => statements.iter().collect(),
        Statement::If(_, _, then, other) => {
            let mut v = vec![&**then];
            v.extend(other.as_deref());
            v
        }
        Statement::While(_, _, body) | Statement::DoWhile(_, body, _) => vec![&**body],
        Statement::For(_, init, _, _, body) => init.iter().chain(body).map(|b| &**b).collect(),
        _ => Vec::new(),
    }
}

struct Walker<'f, 'a> {
    facts: &'f mut Facts<'a>,
    state: &'f BTreeMap<String, String>,
    file: &'f FileTypes,
}

impl<'a> Walker<'_, 'a> {
    fn statement(&mut self, stmt: &'a Statement) {
        match stmt {
            Statement::Assembly { .. } => self.facts.assembly = true,
            Statement::Emit(loc, call) => self.emit(loc, call),
            Statement::Expression(_, e) => self.expression(e),
            Statement::VariableDefinition(_, decl, Some(value)) => {
                if let Some(n) = &decl.name {
                    self.facts.defs.push((n.name.clone(), value));
                }
                self.expression(value);
            }
            Statement::Args(_, named) => {
                for a in named {
                    self.expression(&a.expr);
                }
            }
            Statement::If(_, cond, ..) | Statement::While(_, cond, _) => self.expression(cond),
            Statement::DoWhile(_, _, cond) => self.expression(cond),
            Statement::For(_, _, cond, next, _) => {
                for e in cond.iter().chain(next) {
                    self.expression(e);
                }
            }
            Statement::Return(_, Some(e)) => self.expression(e),
            Statement::Revert(_, _, args) => {
                for e in args {
                    self.expression(e);
                }
            }
            Statement::RevertNamedArgs(_, _, args) => {
                for a in args {
                    self.expression(&a.expr);
                }
            }
            Statement::Try(_, e, returns, catches) => {
                self.expression(e);
                if let Some((_, body)) = returns {
                    self.statement(body);
                }
                for c in catches {
                    match c {
                        solang_parser::pt::CatchClause::Simple(_, _, body)
                        | solang_parser::pt::CatchClause::Named(_, _, _, body) => {
                            self.statement(body)
                        }
                    }
                }
            }
            _ => {}
        }
        for child in child_statements(stmt) {
            self.statement(child);
        }
    }

    /// Records an `emit`. Its own call is not an internal call: only the
    /// arguments are walked.
    fn emit(&mut self, loc: &Loc, call: &'a Expression) {
        let (callee, args): (&Expression, Vec<&Expression>) = match call {
            Expression::FunctionCall(_, callee, args) => (callee, args.iter().collect()),
            Expression::NamedFunctionCall(_, callee, args) => {
                (callee, args.iter().map(|a| &a.expr).collect())
            }
            _ => return,
        };
        let event = match callee {
            Expression::Variable(id) | Expression::MemberAccess(_, _, id) => id.name.clone(),
            _ => return,
        };
        for a in &args {
            self.expression(a);
        }
        self.facts.emits.push(Emit {
            at: range(loc),
            event,
            args,
        });
    }

    fn expression(&mut self, e: &'a Expression) {
        use Expression::*;
        if let Some((lhs, rhs)) = assignment(e) {
            let declared: Vec<&str> = match lhs {
                List(_, params) => params
                    .iter()
                    .filter_map(|(_, p)| p.as_ref()?.name.as_ref())
                    .map(|n| n.name.as_str())
                    .collect(),
                _ => Vec::new(),
            };
            for n in declared {
                self.facts.defs.push((n.to_string(), rhs));
            }
            for target in targets_of(lhs) {
                self.assigned(target, rhs);
            }
        }
        match e {
            PostIncrement(_, target)
            | PostDecrement(_, target)
            | PreIncrement(_, target)
            | PreDecrement(_, target)
            | Delete(_, target) => {
                if self.writes_storage(target) {
                    self.store(target);
                }
            }
            FunctionCall(_, callee, args) => self.call(callee, args.iter().collect()),
            NamedFunctionCall(_, callee, args) => {
                self.call(callee, args.iter().map(|a| &a.expr).collect())
            }
            _ => {}
        }
        for child in children(e) {
            self.expression(child);
        }
    }

    fn assigned(&mut self, target: &'a Expression, value: &'a Expression) {
        if self.writes_storage(target) {
            self.store(target);
            self.facts.stored.extend(flow_idents(value));
        } else if let Some(Root::Name(local)) = root(target) {
            // `x = v`, and `x.f = v` or `x[i] = v` on a memory local: the
            // value becomes part of `x`, which may be written back later.
            self.facts.defs.push((local.to_string(), value));
        }
    }

    /// Whether the expression is rooted in storage: `x`, `x[i]` or `x.f`
    /// where `x` may be a state variable or is a `storage` local.
    fn on_storage(&self, e: &Expression) -> bool {
        matches!(root(e), Some(Root::Name(r)) if self.facts.is_storage(r))
    }

    /// Whether writing to this target may write storage: it is rooted in
    /// storage, or in a call or `new` (`_s().value`, `LibD.ds().owner`,
    /// `StorageSlot.getAddressSlot(SLOT).value`), which may return a
    /// storage reference.
    fn writes_storage(&self, target: &Expression) -> bool {
        matches!(root(target), Some(Root::Call)) || self.on_storage(target)
    }

    /// A name that is neither a local nor a state variable of the contract
    /// or its bases in this file, nor a global: a library or contract name.
    fn is_type_name(&self, name: &str) -> bool {
        !self.facts.locals.contains(name)
            && !self.state.contains_key(name)
            && !GLOBALS.contains(&name)
    }

    fn store(&mut self, e: &Expression) {
        self.facts.stored.extend(idents(e));
    }

    fn call(&mut self, callee: &'a Expression, args: Vec<&'a Expression>) {
        let callee = match callee {
            Expression::FunctionCallBlock(_, inner, _) => &**inner,
            other => other,
        };
        if transparent(callee, args.len()) {
            return;
        }
        let stores = match callee {
            // An internal call, which may store its arguments.
            Expression::Variable(_) => true,
            Expression::MemberAccess(_, base, method) => match &**base {
                Expression::Variable(id) if id.name == "super" || id.name == "this" => true,
                // `Lib.f(x)` or `Contract.f(x)` called by name, such as
                // `ERC1967Utils.upgradeToAndCall(impl, "")`: may store `x`.
                Expression::Variable(id) if self.is_type_name(&id.name) => true,
                _ => {
                    self.on_storage(base)
                        && (method.name == "push"
                            || method.name == "pop"
                            || self.library_call_on(base))
                }
            },
            _ => false,
        };
        if stores {
            if let Expression::MemberAccess(_, base, _) = callee {
                self.store(base);
            }
            for a in args {
                self.store(a);
            }
        }
    }

    /// Whether a method called on this storage value may come from a
    /// `using ... for` directive and store its arguments. A receiver whose
    /// type is a contract, an interface or an address makes an external call
    /// (`token.safeTransferFrom(...)` through SafeERC20): it stores nothing
    /// here.
    fn library_call_on(&self, base: &Expression) -> bool {
        let usings = &self.file.usings;
        if usings.is_empty() {
            return false;
        }
        let ty = match base {
            Expression::Variable(id) => self.state.get(&id.name),
            _ => None,
        };
        if ty.is_some_and(|t| self.file.is_contract_type(t)) {
            return false;
        }
        if usings.contains("*") {
            return true;
        }
        match base {
            Expression::Variable(id) => match ty {
                Some(ty) => usings.contains(ty),
                // Inherited from a base this file cannot see: cannot tell.
                None => !self.facts.locals.contains(&id.name),
            },
            // A member or an element: its type is not known here.
            _ => true,
        }
    }
}

/// What a target such as `x[i].f` is rooted in.
enum Root<'e> {
    /// A name: `x` for `x`, `x[i]`, `x.f`, `(x)`.
    Name(&'e str),
    /// A call or `new`: `f().x`, `L.g(a).x`.
    Call,
}

fn root(e: &Expression) -> Option<Root<'_>> {
    match e {
        Expression::Variable(id) => Some(Root::Name(&id.name)),
        Expression::MemberAccess(_, base, _)
        | Expression::ArraySubscript(_, base, _)
        | Expression::ArraySlice(_, base, ..)
        | Expression::Parenthesis(_, base) => root(base),
        Expression::FunctionCall(..) | Expression::NamedFunctionCall(..) | Expression::New(..) => {
            Some(Root::Call)
        }
        _ => None,
    }
}

/// A call whose result depends only on its arguments: a type conversion, a
/// conversion to a contract or struct type with one argument, a built-in
/// function, `abi.*`, `bytes.concat`, `string.concat`.
fn transparent(callee: &Expression, args: usize) -> bool {
    match callee {
        Expression::Type(..) => true,
        Expression::Variable(id) => {
            BUILTINS.contains(&id.name.as_str())
                || (args == 1 && id.name.starts_with(|c: char| c.is_ascii_uppercase()))
        }
        Expression::MemberAccess(_, base, _) => matches!(
            &**base,
            Expression::Variable(id) if ["abi", "bytes", "string"].contains(&id.name.as_str())
        ),
        _ => false,
    }
}

/// Whether the expression holds a call that is not transparent.
fn unknown_call(e: &Expression) -> bool {
    holds_unknown_call(e, true)
}

/// Whether a value holds a call that is not transparent, an assignment
/// inside it that records its own value counting by its left side only: a
/// call on its right side reaches the value through that record (see
/// [`records_its_value`]).
fn flow_unknown_call(e: &Expression) -> bool {
    holds_unknown_call(e, false)
}

/// [`unknown_call`], or with `through` false [`flow_unknown_call`].
fn holds_unknown_call(e: &Expression, through: bool) -> bool {
    if !through {
        if let Some((lhs, _)) = assignment(e).filter(|(lhs, _)| records_its_value(lhs)) {
            return holds_unknown_call(lhs, true);
        }
    }
    let here = match e {
        Expression::FunctionCall(_, callee, args) => !transparent(unblock(callee), args.len()),
        Expression::NamedFunctionCall(_, callee, args) => !transparent(unblock(callee), args.len()),
        Expression::New(..) => true,
        _ => false,
    };
    here || children(e)
        .into_iter()
        .any(|child| holds_unknown_call(child, through))
}

fn unblock(callee: &Expression) -> &Expression {
    match callee {
        Expression::FunctionCallBlock(_, inner, _) => inner,
        other => other,
    }
}

/// The two sides of an assignment, `=` or compound, if `e` is one.
fn assignment(e: &Expression) -> Option<(&Expression, &Expression)> {
    use Expression::*;
    match e {
        Assign(_, lhs, rhs)
        | AssignOr(_, lhs, rhs)
        | AssignAnd(_, lhs, rhs)
        | AssignXor(_, lhs, rhs)
        | AssignShiftLeft(_, lhs, rhs)
        | AssignShiftRight(_, lhs, rhs)
        | AssignAdd(_, lhs, rhs)
        | AssignSubtract(_, lhs, rhs)
        | AssignMultiply(_, lhs, rhs)
        | AssignDivide(_, lhs, rhs)
        | AssignModulo(_, lhs, rhs) => Some((lhs, rhs)),
        _ => None,
    }
}

/// What the left side of an assignment writes: each part of a tuple, or
/// the side itself.
fn targets_of(lhs: &Expression) -> Vec<&Expression> {
    match lhs {
        Expression::List(_, params) => params
            .iter()
            .filter_map(|(_, p)| p.as_ref())
            .map(|p| &p.ty)
            .collect(),
        other => vec![other],
    }
}

/// Whether an assignment with this left side records its own value: every
/// target is rooted in a name or a call, so the walker, which visits the
/// assignment too, either stores the value or gives it to a local. The
/// value of a larger expression around it then reaches its right side
/// through that record, and need not walk it again: a statement of nested
/// assignments is read in time that grows with its length, not its square.
fn records_its_value(lhs: &Expression) -> bool {
    targets_of(lhs).iter().all(|t| root(t).is_some())
}

/// Names mentioned in an expression, except the name of a called function.
/// With `through` false, an assignment inside it that records its own value
/// gives only the names of its left side.
fn names_in(e: &Expression, through: bool) -> BTreeSet<String> {
    fn walk(e: &Expression, through: bool, out: &mut BTreeSet<String>) {
        if !through {
            if let Some((lhs, _)) = assignment(e).filter(|(lhs, _)| records_its_value(lhs)) {
                walk(lhs, true, out);
                return;
            }
        }
        match e {
            Expression::Variable(id) => {
                out.insert(id.name.clone());
            }
            Expression::FunctionCall(_, callee, args) => {
                if !matches!(unblock(callee), Expression::Variable(_)) {
                    walk(callee, through, out);
                }
                for a in args {
                    walk(a, through, out);
                }
            }
            Expression::NamedFunctionCall(_, callee, args) => {
                if !matches!(unblock(callee), Expression::Variable(_)) {
                    walk(callee, through, out);
                }
                for a in args {
                    walk(&a.expr, through, out);
                }
            }
            other => {
                for child in children(other) {
                    walk(child, through, out);
                }
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(e, through, &mut out);
    out
}

/// Names mentioned in an expression, except the name of a called function.
fn idents(e: &Expression) -> BTreeSet<String> {
    names_in(e, true)
}

/// The names whose data flows into a value through it, as far as the
/// value itself must say: see [`records_its_value`].
fn flow_idents(e: &Expression) -> BTreeSet<String> {
    names_in(e, false)
}

/// The expressions directly inside an expression.
fn children(e: &Expression) -> Vec<&Expression> {
    use Expression::*;
    match e {
        MemberAccess(_, base, _) => vec![base],
        ConditionalOperator(_, a, b, c) => vec![a, b, c],
        ArraySubscript(_, a, i) => std::iter::once(&**a).chain(i.as_deref()).collect(),
        ArraySlice(_, a, from, to) => std::iter::once(&**a)
            .chain(from.as_deref())
            .chain(to.as_deref())
            .collect(),
        FunctionCall(_, callee, args) => std::iter::once(&**callee).chain(args).collect(),
        FunctionCallBlock(_, callee, block) => {
            let mut v = vec![&**callee];
            if let Statement::Args(_, named) = &**block {
                v.extend(named.iter().map(|a| &a.expr));
            }
            v
        }
        NamedFunctionCall(_, callee, args) => std::iter::once(&**callee)
            .chain(args.iter().map(|a| &a.expr))
            .collect(),
        List(_, params) => params
            .iter()
            .filter_map(|(_, p)| p.as_ref())
            .map(|p| &p.ty)
            .collect(),
        ArrayLiteral(_, items) => items.iter().collect(),
        _ => {
            let (left, right) = e.components();
            left.into_iter().chain(right).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::scan_solidity;
    use super::super::test_support::*;
    use crate::{Finding, Position, Severity, Source};
    use std::path::Path;

    const EVENT: &str = "sol/event-without-view";

    fn events_in(src: &str) -> Vec<Finding> {
        let found = scan_solidity(Path::new("C.sol"), src, &all);
        assert!(found.iter().all(|f| f.rule == EVENT), "{found:#?}");
        found
    }

    #[test]
    fn deposit_announced_and_not_stored_is_flagged() {
        let path = fixture_dir("sol-event-without-view/flagged").join("Vault.sol");
        let found = scan_file(&path);
        assert_eq!(rule_ids(&found), [EVENT], "{found:#?}");
        let f = &found[0];
        assert_eq!(f.severity, Severity::Info);
        assert_eq!(f.source, Source::Assumption);
        assert_eq!(
            f.start,
            Position {
                line: 24,
                column: 9
            }
        );
        assert!(f.message.contains("Deposited"), "{}", f.message);
        assert!(f.message.contains("Vault"), "{}", f.message);
    }

    #[test]
    fn each_emit_that_stores_nothing_is_flagged() {
        let path = fixture_dir("sol-event-without-view/flagged").join("Tips.sol");
        let found = scan_file(&path);
        let lines: Vec<u32> = found.iter().map(|f| f.start.line).collect();
        assert_eq!(lines, [15, 19], "{found:#?}");
    }

    #[test]
    fn look_alikes_are_clean() {
        let dir = fixture_dir("sol-event-without-view/clean");
        let mut names = Vec::new();
        let mut noisy = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            for f in scan_file(&path) {
                noisy.push(format!("{name}:{}: {}", f.start.line, f.message));
            }
            names.push(name);
        }
        noisy.sort();
        assert!(noisy.is_empty(), "{noisy:#?}");
        names.sort();
        assert_eq!(
            names,
            [
                "Abstract.sol",
                "CopyChangeWriteBack.sol",
                "InheritedMint.sol",
                "Interface.sol",
                "InternalEmit.sol",
                "Library.sol",
                "PublicMapping.sol",
                "StorageThroughCalls.sol",
                "Store.sol",
                "StructInMapping.sol",
                "Token.sol",
                "Unsure.sol",
            ]
        );
    }

    /// A file, the edits that take away what keeps it silent, and the
    /// events then flagged.
    type Undo = (
        &'static str,
        &'static [(&'static str, &'static str)],
        &'static [&'static str],
    );

    /// Each look-alike, with what keeps it silent taken away, is flagged.
    #[test]
    fn look_alikes_are_flagged_without_what_keeps_them_silent() {
        let dir = fixture_dir("sol-event-without-view/clean");
        let cases: [Undo; 6] = [
            (
                "Token.sol",
                &[
                    ("_balances[msg.sender] -= value;", ""),
                    ("_balances[to] += value;", ""),
                ],
                &["Transfer"],
            ),
            (
                "InternalEmit.sol",
                &[("uint256 amount) private", "uint256 amount) external")],
                &["Credited"],
            ),
            (
                "PublicMapping.sol",
                &[(" deposits", " ledger")],
                &["Deposited"],
            ),
            (
                "InheritedMint.sol",
                &[("_mint(to, amount);", "")],
                &["Minted"],
            ),
            (
                "InheritedMint.sol",
                &[("using EnumerableSet for EnumerableSet.AddressSet;", "")],
                &["Joined"],
            ),
            (
                "Unsure.sol",
                &[("emit Ping()", "emit Total(7)")],
                &["Total"],
            ),
        ];
        for (file, edits, events) in cases {
            let mut src = read(&dir.join(file));
            for (from, to) in edits {
                assert!(src.contains(from), "{file}: {from}");
                src = src.replace(from, to);
            }
            let found = scan_solidity(Path::new(file), &src, &all);
            assert_eq!(found.len(), events.len(), "{file}: {found:#?}");
            for (f, event) in found.iter().zip(events) {
                assert!(f.message.contains(event), "{file}: {}", f.message);
            }
        }
    }

    #[test]
    fn event_rule_respects_the_switch() {
        let path = fixture_dir("sol-event-without-view/flagged").join("Vault.sol");
        let found = scan_solidity(&path, &read(&path), &|id| id != EVENT);
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn stems_drop_affixes_and_past_tense() {
        let cases: [(&str, &[&str]); 10] = [
            ("Deposited", &["deposit"]),
            ("ValueSet", &["value"]),
            ("SetFee", &["fee"]),
            ("BalanceUpdated", &["balance"]),
            ("OwnershipTransferred", &["ownership", "transfer"]),
            ("Transfer", &["transfer"]),
            ("Stored", &["stor"]),
            ("Tipped", &["tip"]),
            ("ClaimsVerified", &["claim", "verify"]),
            ("Set", &[]),
        ];
        for (event, stem) in cases {
            assert_eq!(super::stem(event), stem, "{event}");
        }
    }

    const FEE: &str = "contract C {
        uint256 private _fee;
        event FeeUpdated(uint256 fee);
        function poke(uint256 f) external { emit FeeUpdated(f); }
        VIEW
    }";

    #[test]
    fn a_view_named_after_the_event_silences_it() {
        let view = "function fee() external view returns (uint256) { return _fee; }";
        assert!(events_in(&FEE.replace("VIEW", view)).is_empty());
        let public_var = "uint256 public feeRate;";
        assert!(events_in(&FEE.replace("VIEW", public_var)).is_empty());
        let plural = "uint256[] public fees;";
        assert!(events_in(&FEE.replace("VIEW", plural)).is_empty());
        let after_a_word = "uint256 public protocolFee;";
        assert!(events_in(&FEE.replace("VIEW", after_a_word)).is_empty());
    }

    /// The match works on whole camel-case words: `tip` is not in
    /// `multiple`, `fee` is not in `feed` or `coffee`.
    #[test]
    fn a_name_matches_on_whole_words_only() {
        for name in [
            "uint256 public multiple;",
            "uint256 public feed;",
            "uint256 public coffee;",
        ] {
            let src = format!(
                "contract C {{
                    {name}
                    event Tipped(uint256 v);
                    event FeeUpdated(uint256 v);
                    function tip(uint256 v) external {{ emit Tipped(v); }}
                    function poke(uint256 v) external {{ emit FeeUpdated(v); }}
                }}"
            );
            assert_eq!(events_in(&src).len(), 2, "{name}");
        }
        let tips = "contract C {
            mapping(address => uint256) public tipsOf;
            event Tipped(uint256 v);
            function tip(uint256 v) external payable { emit Tipped(v); }
        }";
        assert!(events_in(tips).is_empty());
    }

    #[test]
    fn a_view_clients_cannot_call_does_not_count() {
        let view = "function fee() internal view returns (uint256) { return _fee; }";
        assert_eq!(events_in(&FEE.replace("VIEW", view)).len(), 1);
        let private_var = "uint256 private feeRate;";
        assert_eq!(events_in(&FEE.replace("VIEW", private_var)).len(), 1);
        assert_eq!(events_in(&FEE.replace("VIEW", "")).len(), 1);
    }

    #[test]
    fn a_getter_in_a_base_of_the_same_file_counts() {
        let src = "contract Base { mapping(address => uint256) public deposits; }
        contract V is Base {
            event Deposited(address from, uint256 amount);
            function deposit() external payable { emit Deposited(msg.sender, msg.value); }
        }";
        assert!(events_in(src).is_empty());
        let without_base = src.replace("is Base ", "");
        assert_eq!(events_in(&without_base).len(), 1);
    }

    #[test]
    fn data_derived_from_an_argument_and_stored_counts() {
        let src = "contract C {
            uint256 private _fees;
            event Paid(address from, uint256 amount);
            function pay(uint256 amount) external {
                uint256 cut = amount / 100;
                _fees += cut;
                emit Paid(msg.sender, amount);
            }
        }";
        assert!(events_in(src).is_empty());
    }

    #[test]
    fn named_arguments_are_judged_the_same_way() {
        let src = "contract C {
            event Deposited(address from, uint256 amount);
            function deposit(uint256 amount) external {
                emit Deposited({from: msg.sender, amount: amount});
            }
        }";
        assert_eq!(events_in(src).len(), 1);
        let stored = src.replace("emit Deposited(", "_seen.push(amount); emit Deposited(");
        let stored = stored.replace(
            "event Deposited",
            "uint256[] private _seen; event Deposited",
        );
        assert!(events_in(&stored).is_empty());
    }

    /// A `using` library called on a contract, an interface or an address
    /// makes an external call, like the vault: it stores nothing here.
    #[test]
    fn a_library_call_on_a_contract_or_address_does_not_count_as_storing() {
        let local_interface = "interface IERC20 { function approve(address s, uint256 a) external; }
        library SafeERC20 { function safeTransferFrom(IERC20 t, address f, address to, uint256 a) internal {} }
        contract V {
            using SafeERC20 for IERC20;
            IERC20 private _token;
            event Deposited(address from, uint256 amount);
            function deposit(uint256 amount) external {
                _token.safeTransferFrom(msg.sender, address(this), amount);
                emit Deposited(msg.sender, amount);
            }
        }";
        assert_eq!(events_in(local_interface).len(), 1);
        let imported_interface = local_interface.replace("interface IERC20", "interface Other");
        assert_eq!(events_in(&imported_interface).len(), 1);
        let any_type = local_interface.replace("for IERC20;", "for *;");
        assert_eq!(events_in(&any_type).len(), 1);
        let address = "contract C {
            using Address for address;
            address private _target;
            event Called(bytes data);
            function call(bytes calldata data) external {
                _target.functionCall(data);
                emit Called(data);
            }
        }";
        assert_eq!(events_in(address).len(), 1);
    }

    /// A value returned by `try ... returns (v)` is a plain local: it is not
    /// taken for storage, so emitting it alone is flagged, as the result of
    /// any other external call kept in a local.
    #[test]
    fn a_value_from_try_returns_is_a_plain_local() {
        let src = "interface P { function swap(uint256 x) external returns (uint256); }
        contract C {
            P private _pool;
            event Swapped(uint256 out);
            function swap(uint256 x) external {
                try _pool.swap(x) returns (uint256 out) {
                    emit Swapped(out);
                } catch {}
            }
        }";
        assert_eq!(events_in(src).len(), 1);
    }

    /// A value given through an assignment inside another reaches what the
    /// outer one writes, as when the two are written apart.
    #[test]
    fn a_value_passed_on_by_a_nested_assignment_counts_as_its_own() {
        let case = |body: &str| {
            format!(
                "contract C {{
                uint256 private _total;
                event Moved(uint256 amount);
                function g() internal returns (uint256) {{ return 1; }}
                function move(uint256 amount) external {{ uint256 t; uint256 u; {body} }}
            }}"
            )
        };
        // Stored through a local set inside the stored value.
        assert!(events_in(&case("_total = (t = amount); emit Moved(amount);")).is_empty());
        // Given to a local, which is stored later.
        assert!(events_in(&case("u = (t = amount); _total = u; emit Moved(amount);")).is_empty());
        // Stored through the inner assignment, inside a local's value.
        assert!(events_in(&case("u = (_total = amount); emit Moved(u);")).is_empty());
        // An unknown call on the inner right side.
        assert!(events_in(&case("u = (t = g()) + 1; emit Moved(u);")).is_empty());
        // Nothing stored: flagged, nested or not.
        assert_eq!(
            events_in(&case("u = (t = amount); emit Moved(u);")).len(),
            1
        );
        assert_eq!(
            events_in(&case("t = amount; u = t; emit Moved(u);")).len(),
            1
        );
    }

    #[test]
    fn an_external_call_does_not_count_as_storing() {
        let src = "interface T { function burn(uint256 a) external; }
        contract C {
            T private _t;
            event Burned(uint256 amount);
            function burn(uint256 amount) external {
                _t.burn(amount);
                emit Burned(amount);
            }
        }";
        assert_eq!(events_in(src).len(), 1);
    }

    #[test]
    fn a_parameter_that_shadows_a_state_variable_is_not_storage() {
        let src = "contract C {
            uint256 private amount;
            event Moved(uint256 amount);
            function move(uint256 amount) external { emit Moved(amount); }
        }";
        assert_eq!(events_in(src).len(), 1);
    }

    #[test]
    fn modifiers_and_free_functions_are_left_alone() {
        let src = "event Freed(uint256 v);
        function free(uint256 v) { emit Freed(v); }
        contract C {
            event Entered(address who);
            modifier logged() { emit Entered(msg.sender); _; }
            function go() external logged {}
        }";
        assert!(events_in(src).is_empty());
    }

    /// The rule's time on one statement of `n` nested assignments to
    /// `target`, on a thread with a stack deep enough for the parser.
    fn time_of_nested_assignments(n: usize, target: &str) -> std::time::Duration {
        let src = format!(
            "contract C {{ uint s; event E(uint v); function f(uint p) public {{ uint l; \
             {target} = {}p; emit E(p); }} }}\n",
            format!("{target} = ").repeat(n)
        );
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                let started = std::time::Instant::now();
                std::hint::black_box(scan_solidity(Path::new("C.sol"), &src, &all));
                started.elapsed()
            })
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn nested_assignments_are_read_in_well_under_a_second() {
        for target in ["s", "l"] {
            let took = time_of_nested_assignments(6_000, target);
            assert!(
                took < std::time::Duration::from_secs(5),
                "{target}: {took:?}"
            );
        }
    }

    /// Every Solidity file below `tests/fixtures`, by path.
    fn every_solidity_fixture() -> Vec<std::path::PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "sol") {
                    out.push(path);
                }
            }
        }
        let mut out = Vec::new();
        walk(&fixture_dir(""), &mut out);
        out.sort();
        out
    }

    #[test]
    fn the_verdicts_on_every_fixture_stay_as_they_are() {
        let root = fixture_dir("");
        let mut got: Vec<(String, u32)> = Vec::new();
        for path in every_solidity_fixture() {
            let rel = path.strip_prefix(&root).unwrap().to_string_lossy();
            for f in scan_file(&path) {
                if f.rule == EVENT {
                    got.push((rel.replace('\\', "/"), f.start.line));
                }
            }
        }
        let want: Vec<(String, u32)> = [
            ("sample-project/src/Registry.sol", 22),
            ("sol-event-without-view/flagged/Tips.sol", 15),
            ("sol-event-without-view/flagged/Tips.sol", 19),
            ("sol-event-without-view/flagged/Vault.sol", 24),
        ]
        .into_iter()
        .map(|(p, l)| (p.to_string(), l))
        .collect();
        assert_eq!(got, want);
    }

    /// A function of `n` locals, each given the one before it, written in
    /// the order of the chain, the last one stored: the stored names grow
    /// back along the chain, against the order of the statements.
    fn chain_towards_storage(n: usize) -> String {
        let declared: String = (1..=n).map(|i| format!("uint256 a{i}; ")).collect();
        let chain: String = (1..=n).map(|i| format!("a{i} = a{}; ", i - 1)).collect();
        format!(
            "contract C {{ uint256 private s; event E(uint256 v); \
             function f(uint256 a0) external {{ {declared}{chain}s = a{n}; emit E(a0); }} }}\n"
        )
    }

    /// A function of `n` locals, each given the one before it, written
    /// against the order of the chain, the first given a state variable:
    /// what may come from storage grows along the chain, against the order
    /// of the statements.
    fn chain_from_storage(n: usize) -> String {
        let declared: String = (1..=n).map(|i| format!("uint256 a{i}; ")).collect();
        let chain: String = (1..=n)
            .rev()
            .map(|i| format!("a{i} = a{}; ", i - 1))
            .collect();
        format!(
            "contract C {{ uint256 private a0; event E(uint256 v); \
             function f() external {{ {declared}{chain}emit E(a{n}); }} }}\n"
        )
    }

    /// The rule's time and finding count on `src`, on a thread with a stack
    /// deep enough for the parser.
    fn timed(src: String) -> (std::time::Duration, usize) {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                let started = std::time::Instant::now();
                let found = scan_solidity(Path::new("C.sol"), &src, &all);
                (started.elapsed(), found.len())
            })
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn a_chain_of_many_locals_is_read_in_well_under_a_second() {
        for (name, src) in [
            ("towards storage", chain_towards_storage(3_000)),
            ("from storage", chain_from_storage(3_000)),
        ] {
            let (took, found) = timed(src);
            // The data reaches storage, or may come from it: not flagged.
            assert_eq!(found, 0, "{name}");
            assert!(took < std::time::Duration::from_secs(5), "{name}: {took:?}");
        }
        // Without the last link, the same chains are flagged.
        let cut = chain_towards_storage(50).replace("s = a50; ", "");
        assert_eq!(timed(cut).1, 1);
        let cut = chain_from_storage(50).replace("a1 = a0; ", "a1 = 1; ");
        assert_eq!(timed(cut).1, 1);
    }
}
