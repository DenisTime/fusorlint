//! Rules about keys, URLs and environment variables: `ts/key-in-url`,
//! `ts/plain-http-transport`, `ts/public-env-key`.
//!
//! A key in a message loses its secret where every finding is made,
//! [`Finding::new`].

use super::signal::{library_of, Library};
use super::RuleCx;
use crate::data::find_keys;
use crate::Finding;
use oxc_ast::ast::{
    Argument, BinaryOperator, BindingIdentifier, BindingPattern, CallExpression, Expression,
    Function, ImportDeclaration, ImportDeclarationSpecifier, LogicalOperator, NewExpression,
    Program, StringLiteral, TSTypeParameter, TemplateLiteral, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{walk, Visit};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::{ScopeFlags, ScopeId};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

const KEY_IN_URL: &str = "ts/key-in-url";
const PLAIN_HTTP: &str = "ts/plain-http-transport";
const PUBLIC_ENV_KEY: &str = "ts/public-env-key";

/// `ts/key-in-url` in a string literal: a key anywhere in it, with or
/// without an import signal. The literal is read as written in the source,
/// so the range covers the key itself even after an escape.
pub(super) fn key_in_string(s: &StringLiteral<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    let Some(raw) = s.raw.as_ref() else {
        return;
    };
    keys_in(raw.as_str(), s.span.start, cx, out);
}

/// `ts/key-in-url` in a template literal, tagged or not. Each piece between
/// interpolations is read alone, so `fk_${id}.${secret}` is not a key.
pub(super) fn key_in_template(t: &TemplateLiteral<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    for q in &t.quasis {
        keys_in(q.value.raw.as_str(), q.span.start, cx, out);
    }
}

/// `ts/plain-http-transport` and `ts/public-env-key` over a whole file: its
/// transports are read once, and the findings of the first rule come before
/// those of the second.
pub(super) fn transport_rules(p: &Program<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    let plain = !cx.signal.fusorkit && (cx.enabled)(PLAIN_HTTP);
    let public = (cx.enabled)(PUBLIC_ENV_KEY);
    if !plain && !public || !may_have_transports(p, cx) {
        return;
    }
    let sites = transport_sites(p, cx);
    if plain {
        plain_http_transport(&sites, cx, out);
    }
    if public {
        public_env_key(&sites, cx, out);
    }
}

/// `ts/plain-http-transport`: viem's `http(...)` or an ethers JSON-RPC
/// provider whose URL argument reads an environment variable that by its
/// name holds the endpoint (see [`names_an_endpoint`]), or puts into the URL
/// a variable that by its name holds a key, in a file without the fusorkit
/// signal. A key variable given as the whole URL is not reported, nor one
/// with a public prefix: `ts/public-env-key` speaks of that one.
fn plain_http_transport(sites: &[Site], cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    for site in sites {
        let (what, after) = match &site.transport {
            Transport::ViemHttp => (
                "viem's http transport".to_string(),
                "viem prints that URL in its error messages",
            ),
            Transport::Provider(name) if JSON_RPC_PROVIDERS.contains(&name.as_str()) => (
                format!("This ethers {name}"),
                "the key shows wherever that URL is logged or printed",
            ),
            _ => continue,
        };
        let Some(url) = &site.url else {
            continue;
        };
        let key = url
            .embedded
            .iter()
            .find(|v| names_a_secret(v) && !PUBLIC_PREFIXES.iter().any(|p| v.starts_with(p)));
        let message = if let Some(var) = key {
            format!(
                "{what} receives a URL with {var} put into it, a variable whose name says it \
                 holds a key; the key then sits in the URL, and {after}."
            )
        } else if let Some(var) = url.vars.iter().find(|v| names_an_endpoint(v)) {
            format!(
                "{what} takes its URL from {var}, a variable whose name says it holds the \
                 endpoint; if the key is in that URL, {after}."
            )
        } else {
            continue;
        };
        let instead = "Keep the key out of the URL and send it in the X-API-Key header, as \
                       Quant's documentation prefers for servers.";
        out.extend(cx.finding(PLAIN_HTTP, url.span, message, instead.to_string()));
    }
}

/// `ts/public-env-key`: an environment variable shipped to the browser (by
/// its prefix) with `KEY` as a word of its name, read anywhere in the
/// arguments of a transport or provider that can take the gateway's URL.
fn public_env_key(sites: &[Site], cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    for site in sites {
        let what = match &site.transport {
            Transport::ViemHttp => "viem's http transport".to_string(),
            Transport::ViemWebSocket => "viem's webSocket transport".to_string(),
            Transport::FusionHttp => "fusorkit's fusionHttp".to_string(),
            Transport::Provider(name) => format!("an ethers {name}"),
        };
        for read in &site.reads {
            let Some((var, prefix)) = read.vars.iter().find_map(|v| {
                let prefix = PUBLIC_PREFIXES.iter().find(|p| v.starts_with(*p))?;
                names_a_key(v).then_some((v, prefix))
            }) else {
                continue;
            };
            let message = format!(
                "{var} reaches {what}; with the prefix {prefix}, its value is copied into the \
                 code that every visitor downloads."
            );
            let instead = "Keep the key on a server: read it there from a variable without a \
                           public prefix, and let the browser call your server instead of the \
                           endpoint.";
            out.extend(cx.finding(PUBLIC_ENV_KEY, read.span, message, instead.to_string()));
        }
    }
}

/// Whether a variable's name says it holds the endpoint: it holds `FUSION`
/// or ends with `RPC_URL`, and it is not named as a secret (see
/// [`names_a_secret`]). A variable named as a key holds the key, not the
/// endpoint.
fn names_an_endpoint(var: &str) -> bool {
    (var.contains("FUSION") || var.ends_with("RPC_URL")) && !names_a_secret(var)
}

/// Whether a `_`-separated part of a variable's name names a secret: `KEY`,
/// `KEYS`, `APIKEY`, `SECRET` or `TOKEN`.
fn names_a_secret(var: &str) -> bool {
    var.split('_')
        .any(|w| matches!(w, "KEY" | "KEYS" | "APIKEY" | "SECRET" | "TOKEN"))
}

/// Whether a variable's name has `KEY`, `KEYS` or `APIKEY` as one of its
/// `_`-separated words: `NEXT_PUBLIC_API_KEY`, not `NEXT_PUBLIC_KEYCLOAK_URL`.
fn names_a_key(var: &str) -> bool {
    var.split('_')
        .any(|w| matches!(w, "KEY" | "KEYS" | "APIKEY"))
}

/// The ethers providers that take an HTTP URL.
const JSON_RPC_PROVIDERS: [&str; 3] = [
    "JsonRpcProvider",
    "StaticJsonRpcProvider",
    "JsonRpcBatchProvider",
];

/// The ethers providers that can take the gateway's URL.
const GATEWAY_PROVIDERS: [&str; 4] = [
    "JsonRpcProvider",
    "StaticJsonRpcProvider",
    "JsonRpcBatchProvider",
    "WebSocketProvider",
];

/// The prefixes by which bundlers copy a variable into the browser's code.
const PUBLIC_PREFIXES: [&str; 4] = ["NEXT_PUBLIC_", "VITE_", "PUBLIC_", "REACT_APP_"];

/// A transport or provider that can take the gateway's URL.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Transport {
    /// viem's own `http`, in a file with the viem signal or that takes it
    /// from wagmi.
    ViemHttp,
    /// viem's own `webSocket`, likewise.
    ViemWebSocket,
    /// fusorkit's `fusionHttp`, imported in this file.
    FusionHttp,
    /// One of [`GATEWAY_PROVIDERS`], built with `new`, in a file with the
    /// ethers or Hardhat signal.
    Provider(String),
}

/// A call or `new` of a transport, with the environment variables that
/// reach it.
struct Site {
    transport: Transport,
    /// The first argument, where the transports take their URL, when it is
    /// built from environment variables.
    url: Option<Reach>,
    /// Every environment read anywhere in the arguments, directly or
    /// through a `const`.
    reads: Vec<Reach>,
}

/// An expression and the environment variables it reads.
struct Reach {
    span: Span,
    vars: Vec<String>,
    /// Those of `vars` put into the value rather than given as the whole of
    /// it (see [`Scopes::embedded_vars`]); read for a URL only.
    embedded: Vec<String>,
}

/// Whether the file may hold a transport, by one cheap walk: every call or
/// `new` that [`transport_sites`] takes passes this test, so a file without
/// one is spared the three walks that resolve names by scope.
fn may_have_transports(p: &Program<'_>, cx: &RuleCx<'_>) -> bool {
    #[derive(Default)]
    struct Look {
        found: bool,
        /// Local names of `fusionHttp` imported from fusorkit.
        fusion: HashSet<String>,
        /// Names called as plain identifiers.
        called: HashSet<String>,
    }
    struct Walk<'c, 's> {
        cx: &'c RuleCx<'s>,
        look: Look,
    }
    impl<'a> Visit<'a> for Walk<'_, '_> {
        fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
            if is_fusorkit(&it.source.value) {
                for spec in it.specifiers.iter().flatten() {
                    if let ImportDeclarationSpecifier::ImportSpecifier(s) = spec {
                        if s.imported.name() == "fusionHttp" {
                            self.look.fusion.insert(s.local.name.to_string());
                        }
                    }
                }
            }
            walk::walk_import_declaration(self, it);
        }

        fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
            let cx = self.cx;
            if cx.viem()
                && matches!(
                    cx.scope.library_callee(&it.callee),
                    Some("http" | "webSocket")
                )
            {
                self.look.found = true;
            }
            match it.callee.get_inner_expression() {
                Expression::Identifier(i) => {
                    if !self.look.called.contains(i.name.as_str()) {
                        self.look.called.insert(i.name.to_string());
                    }
                }
                Expression::StaticMemberExpression(m) if m.property.name == "fusionHttp" => {
                    self.look.found = true;
                }
                _ => {}
            }
            walk::walk_call_expression(self, it);
        }

        fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
            let cx = self.cx;
            if (cx.signal.ethers || cx.signal.hardhat)
                && cx
                    .scope
                    .library_callee(&it.callee)
                    .is_some_and(|n| GATEWAY_PROVIDERS.contains(&n))
            {
                self.look.found = true;
            }
            walk::walk_new_expression(self, it);
        }
    }
    let mut w = Walk {
        cx,
        look: Look::default(),
    };
    w.visit_program(p);
    let look = w.look;
    look.found || look.fusion.iter().any(|n| look.called.contains(n))
}

/// The transports of a file, in source order.
fn transport_sites(p: &Program<'_>, cx: &RuleCx<'_>) -> Vec<Site> {
    let mut declare = Declare::default();
    declare.visit_program(p);
    let mut scopes = declare.scopes;
    let mut values = Values {
        scopes: &scopes,
        at: Cursor::default(),
        consts: HashMap::new(),
        embedded: HashMap::new(),
    };
    values.visit_program(p);
    let Values {
        consts, embedded, ..
    } = values;
    scopes.consts = consts;
    scopes.embedded = embedded;
    let mut sites = Sites {
        scopes: &scopes,
        at: Cursor::default(),
        cx,
        out: Vec::new(),
    };
    sites.visit_program(p);
    sites.out
}

/// The scopes of a file, numbered in the order the walk enters them, with
/// the names each declares. A name used somewhere means the declaration in
/// the nearest scope around it that declares the name.
#[derive(Default)]
struct Scopes {
    parent: Vec<Option<usize>>,
    /// Name to the start of each of its bindings, for each scope.
    names: Vec<HashMap<String, Vec<u32>>>,
    /// Bindings (by start) imported from fusorkit as `fusionHttp`.
    fusion_http: HashSet<u32>,
    /// Bindings (by start) that stand for fusorkit as a whole.
    fusorkit: HashSet<u32>,
    /// `const` bindings (by start) whose value reads environment variables,
    /// with those variables.
    consts: HashMap<u32, Vec<String>>,
    /// The same bindings, with the variables their value puts into a text
    /// rather than gives whole.
    embedded: HashMap<u32, Vec<String>>,
}

/// What a name means where it is used.
enum Binding {
    /// Declared nowhere around: a global.
    Global,
    /// One declaration, by its start.
    One(u32),
    /// Declared more than once in the same scope.
    Many,
}

impl Scopes {
    fn resolve(&self, name: &str, scope: usize) -> Binding {
        let mut at = Some(scope).filter(|&s| s < self.names.len());
        while let Some(s) = at {
            if let Some(starts) = self.names[s].get(name) {
                return match starts.as_slice() {
                    [one] => Binding::One(*one),
                    _ => Binding::Many,
                };
            }
            at = self.parent[s];
        }
        Binding::Global
    }

    fn is_global(&self, name: &str, scope: usize) -> bool {
        matches!(self.resolve(name, scope), Binding::Global)
    }

    /// The environment variable that `e` itself reads, if it reads one:
    /// `process.env.X`, `process.env["X"]`, `import.meta.env.X`,
    /// `Deno.env.get("X")`, with Node's `process` and Deno's `Deno` (names
    /// not declared around `scope`).
    ///
    /// A name that is not an identifier (`process.env["A B"]`) is not taken:
    /// it would be copied into a message as written.
    fn env_read(&self, e: &Expression<'_>, scope: usize) -> Option<String> {
        self.env_name(e, scope).filter(|n| is_identifier(n))
    }

    fn env_name(&self, e: &Expression<'_>, scope: usize) -> Option<String> {
        let e = e.get_inner_expression();
        if let Some(m) = e.as_member_expression() {
            let env = m.object().get_inner_expression().as_member_expression()?;
            if env.static_property_name() != Some("env") {
                return None;
            }
            let from_env = match env.object().get_inner_expression() {
                Expression::Identifier(i) => {
                    i.name == "process" && self.is_global("process", scope)
                }
                Expression::MetaProperty(mp) => {
                    mp.meta.name == "import" && mp.property.name == "meta"
                }
                _ => false,
            };
            return from_env
                .then(|| m.static_property_name().map(str::to_string))
                .flatten();
        }
        if let Expression::CallExpression(c) = e {
            let get = c.callee.get_inner_expression().as_member_expression()?;
            let env = get.object().get_inner_expression().as_member_expression()?;
            let deno = matches!(env.object().get_inner_expression(),
                Expression::Identifier(i) if i.name == "Deno" && self.is_global("Deno", scope));
            if get.static_property_name() == Some("get")
                && env.static_property_name() == Some("env")
                && deno
            {
                if let Some(Expression::StringLiteral(s)) =
                    c.arguments.first().and_then(|a| a.as_expression())
                {
                    return Some(s.value.to_string());
                }
            }
        }
        None
    }

    /// The variables a name used in `scope` holds, when it means a `const`
    /// whose value reads them.
    fn const_vars(&self, name: &str, scope: usize) -> &[String] {
        match self.resolve(name, scope) {
            Binding::One(start) => self.consts.get(&start).map_or(&[], Vec::as_slice),
            Binding::Global | Binding::Many => &[],
        }
    }

    /// The variables that the `const` a name means puts into its value.
    fn const_embedded(&self, name: &str, scope: usize) -> &[String] {
        match self.resolve(name, scope) {
            Binding::One(start) => self.embedded.get(&start).map_or(&[], Vec::as_slice),
            Binding::Global | Binding::Many => &[],
        }
    }

    /// The environment variables a value puts into a text rather than gives
    /// whole: read in an expression of a template or an operand of `+`
    /// (`inside`), directly or, with `follow`, through the `const` a name
    /// means. A `??`, `||` or conditional passes its branches through as
    /// they are.
    fn embedded_vars(
        &self,
        e: &Expression<'_>,
        scope: usize,
        follow: bool,
        inside: bool,
        out: &mut Vec<String>,
    ) {
        let e = e.get_inner_expression();
        match e {
            Expression::Identifier(i) if follow => {
                if inside {
                    out.extend(self.const_vars(&i.name, scope).iter().cloned());
                }
                out.extend(self.const_embedded(&i.name, scope).iter().cloned());
            }
            Expression::TemplateLiteral(t) => {
                for x in &t.expressions {
                    self.embedded_vars(x, scope, follow, true, out);
                }
            }
            Expression::BinaryExpression(b) if b.operator == BinaryOperator::Addition => {
                self.embedded_vars(&b.left, scope, follow, true, out);
                self.embedded_vars(&b.right, scope, follow, true, out);
            }
            Expression::LogicalExpression(l) if l.operator != LogicalOperator::And => {
                self.embedded_vars(&l.left, scope, follow, inside, out);
                self.embedded_vars(&l.right, scope, follow, inside, out);
            }
            Expression::ConditionalExpression(c) => {
                self.embedded_vars(&c.consequent, scope, follow, inside, out);
                self.embedded_vars(&c.alternate, scope, follow, inside, out);
            }
            _ if inside => out.extend(self.env_read(e, scope)),
            _ => {}
        }
    }

    /// The environment variables a value is built from: read directly, in a
    /// template, a `+`, a `??` or `||`, a conditional, or (with `follow`)
    /// through the `const` a name means. One step only: a `const`'s own
    /// value is read without `follow`.
    fn env_vars(&self, e: &Expression<'_>, scope: usize, follow: bool, out: &mut Vec<String>) {
        let e = e.get_inner_expression();
        match e {
            Expression::Identifier(i) if follow => {
                out.extend(self.const_vars(&i.name, scope).iter().cloned());
            }
            Expression::TemplateLiteral(t) => {
                for x in &t.expressions {
                    self.env_vars(x, scope, follow, out);
                }
            }
            Expression::BinaryExpression(b) if b.operator == BinaryOperator::Addition => {
                self.env_vars(&b.left, scope, follow, out);
                self.env_vars(&b.right, scope, follow, out);
            }
            Expression::LogicalExpression(l) if l.operator != LogicalOperator::And => {
                self.env_vars(&l.left, scope, follow, out);
                self.env_vars(&l.right, scope, follow, out);
            }
            Expression::ConditionalExpression(c) => {
                self.env_vars(&c.consequent, scope, follow, out);
                self.env_vars(&c.alternate, scope, follow, out);
            }
            _ => out.extend(self.env_read(e, scope)),
        }
    }

    /// Whether a callee used in `scope` is fusorkit's `fusionHttp`: a name
    /// that means the import from fusorkit, or a member of a name that means
    /// fusorkit as a whole.
    fn is_fusion_http(&self, callee: &Expression<'_>, scope: usize) -> bool {
        let means = |name: &str, set: &HashSet<u32>| matches!(self.resolve(name, scope), Binding::One(start) if set.contains(&start));
        match callee.get_inner_expression() {
            Expression::Identifier(i) => means(&i.name, &self.fusion_http),
            Expression::StaticMemberExpression(m) => {
                m.property.name == "fusionHttp"
                    && matches!(m.object.get_inner_expression(), Expression::Identifier(i)
                        if means(&i.name, &self.fusorkit))
            }
            _ => false,
        }
    }
}

/// `[A-Za-z_][A-Za-z0-9_]*`.
fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_fusorkit(module: &str) -> bool {
    library_of(module) == Some(Library::Fusorkit)
}

/// The scope a later walk is in: the walks enter the scopes in the same
/// order as [`Declare`], so the numbers agree.
#[derive(Clone, Default)]
struct Cursor {
    stack: Vec<usize>,
    next: usize,
}

impl Cursor {
    fn enter(&mut self) {
        self.stack.push(self.next);
        self.next += 1;
    }

    fn leave(&mut self) {
        self.stack.pop();
    }

    fn at(&self) -> usize {
        self.stack.last().copied().unwrap_or(0)
    }
}

/// The first pass: the scopes, and where each name is declared. `var` and
/// the name of a function declaration belong to the scope around them that
/// `var` reaches and to the scope around the function, not where the walk
/// meets them.
#[derive(Default)]
struct Declare {
    scopes: Scopes,
    stack: Vec<usize>,
    /// Var scopes on the stack, as a flag for each entry.
    is_var: Vec<bool>,
    /// Bindings already placed in their scope.
    placed: HashSet<u32>,
}

impl Declare {
    fn declare(&mut self, scope: usize, id: &BindingIdentifier<'_>) {
        self.placed.insert(id.span.start);
        if let Some(names) = self.scopes.names.get_mut(scope) {
            names
                .entry(id.name.to_string())
                .or_default()
                .push(id.span.start);
        }
    }

    fn current(&self) -> usize {
        self.stack.last().copied().unwrap_or(0)
    }

    fn var_scope(&self) -> usize {
        self.stack
            .iter()
            .zip(&self.is_var)
            .rev()
            .find(|(_, v)| **v)
            .map_or(0, |(s, _)| *s)
    }
}

impl<'a> Visit<'a> for Declare {
    fn enter_scope(&mut self, flags: ScopeFlags, _: &Cell<Option<ScopeId>>) {
        let id = self.scopes.parent.len();
        self.scopes.parent.push(self.stack.last().copied());
        self.scopes.names.push(HashMap::new());
        self.stack.push(id);
        self.is_var.push(flags.is_var());
    }

    fn leave_scope(&mut self) {
        self.stack.pop();
        self.is_var.pop();
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        if !self.placed.contains(&it.span.start) {
            self.declare(self.current(), it);
        }
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        if it.kind == VariableDeclarationKind::Var {
            let scope = self.var_scope();
            for d in &it.declarations {
                for id in d.id.get_binding_identifiers() {
                    self.declare(scope, id);
                }
            }
        }
        walk::walk_variable_declaration(self, it);
    }

    /// A type parameter names a type, not a value, so it hides no `const`.
    /// The walk still goes through it, so that the scopes keep their numbers.
    fn visit_ts_type_parameter(&mut self, it: &TSTypeParameter<'a>) {
        self.placed.insert(it.name.span.start);
        walk::walk_ts_type_parameter(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let (true, Some(id)) = (it.is_declaration(), &it.id) {
            self.declare(self.current(), id);
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        if is_fusorkit(&it.source.value) && it.import_kind.is_value() {
            for spec in it.specifiers.iter().flatten() {
                match spec {
                    ImportDeclarationSpecifier::ImportSpecifier(s) => {
                        if s.imported.name() == "fusionHttp" {
                            self.scopes.fusion_http.insert(s.local.span.start);
                        }
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                        self.scopes.fusorkit.insert(s.local.span.start);
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                        self.scopes.fusorkit.insert(s.local.span.start);
                    }
                }
            }
        }
        walk::walk_import_declaration(self, it);
    }
}

/// The second pass: the `const` bindings whose value reads environment
/// variables, with those variables.
struct Values<'s> {
    scopes: &'s Scopes,
    at: Cursor,
    consts: HashMap<u32, Vec<String>>,
    embedded: HashMap<u32, Vec<String>>,
}

impl<'a> Visit<'a> for Values<'_> {
    fn enter_scope(&mut self, _: ScopeFlags, _: &Cell<Option<ScopeId>>) {
        self.at.enter();
    }

    fn leave_scope(&mut self) {
        self.at.leave();
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        if it.kind == VariableDeclarationKind::Const {
            for d in &it.declarations {
                if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init) {
                    let mut vars = Vec::new();
                    self.scopes.env_vars(init, self.at.at(), false, &mut vars);
                    if !vars.is_empty() {
                        let mut embedded = Vec::new();
                        self.scopes
                            .embedded_vars(init, self.at.at(), false, false, &mut embedded);
                        self.consts.insert(id.span.start, vars);
                        if !embedded.is_empty() {
                            self.embedded.insert(id.span.start, embedded);
                        }
                    }
                }
            }
        }
        walk::walk_variable_declaration(self, it);
    }
}

/// The third pass: the transports and what reaches them.
struct Sites<'s, 'c> {
    scopes: &'s Scopes,
    at: Cursor,
    cx: &'s RuleCx<'c>,
    out: Vec<Site>,
}

impl Sites<'_, '_> {
    fn add(&mut self, transport: Transport, args: &[Argument<'_>]) {
        let at = self.at.at();
        let url = args.first().and_then(|a| a.as_expression()).and_then(|e| {
            let mut vars = Vec::new();
            self.scopes.env_vars(e, at, true, &mut vars);
            if vars.is_empty() {
                return None;
            }
            let mut embedded = Vec::new();
            self.scopes.embedded_vars(e, at, true, false, &mut embedded);
            Some(Reach {
                span: e.span(),
                vars,
                embedded,
            })
        });
        let mut reads = Reads {
            scopes: self.scopes,
            at: self.at.clone(),
            out: Vec::new(),
        };
        for arg in args {
            reads.visit_argument(arg);
        }
        self.out.push(Site {
            transport,
            url,
            reads: reads.out,
        });
    }
}

impl<'a> Visit<'a> for Sites<'_, '_> {
    fn enter_scope(&mut self, _: ScopeFlags, _: &Cell<Option<ScopeId>>) {
        self.at.enter();
    }

    fn leave_scope(&mut self) {
        self.at.leave();
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let cx = self.cx;
        let viem = if cx.viem() {
            cx.scope.library_callee(&it.callee)
        } else {
            None
        };
        match viem {
            Some("http") => self.add(Transport::ViemHttp, &it.arguments),
            Some("webSocket") => self.add(Transport::ViemWebSocket, &it.arguments),
            _ if self.scopes.is_fusion_http(&it.callee, self.at.at()) => {
                self.add(Transport::FusionHttp, &it.arguments);
            }
            _ => {}
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        let cx = self.cx;
        if cx.signal.ethers || cx.signal.hardhat {
            if let Some(name) = cx
                .scope
                .library_callee(&it.callee)
                .filter(|n| GATEWAY_PROVIDERS.contains(n))
            {
                self.add(Transport::Provider(name.to_string()), &it.arguments);
            }
        }
        walk::walk_new_expression(self, it);
    }
}

/// The environment reads anywhere in a transport's arguments: in nested
/// objects and arrays (headers, options), templates, calls, functions.
/// A name counts through the `const` it means where it is used.
struct Reads<'s> {
    scopes: &'s Scopes,
    at: Cursor,
    out: Vec<Reach>,
}

impl<'a> Visit<'a> for Reads<'_> {
    fn enter_scope(&mut self, _: ScopeFlags, _: &Cell<Option<ScopeId>>) {
        self.at.enter();
    }

    fn leave_scope(&mut self) {
        self.at.leave();
    }

    fn visit_expression(&mut self, it: &Expression<'a>) {
        let at = self.at.at();
        let vars = match it {
            Expression::Identifier(i) => self.scopes.const_vars(&i.name, at).to_vec(),
            _ => self.scopes.env_read(it, at).into_iter().collect(),
        };
        if vars.is_empty() {
            walk::walk_expression(self, it);
        } else {
            self.out.push(Reach {
                span: it.span(),
                vars,
                embedded: Vec::new(),
            });
        }
    }
}

/// Byte ranges of the keys in `text` that count for the key rules
/// (`ts/key-in-url`, `cfg/key-in-config`).
///
/// A key counts only when its secret holds at least one digit. This is an
/// assumption of this tool, not a fact of the documentation: it keeps
/// database names (`fk_order_items.customer_id`) and placeholders
/// (`fk_XXXXXXXX.XXXXXXXX`) out of an `error`. [`crate::redact`] does not
/// make this exception and hides them anyway.
pub(crate) fn counted_keys(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    find_keys(text).into_iter().filter(|&(start, end)| {
        let secret = text[start..end].split_once('.').map_or("", |(_, s)| s);
        secret.bytes().any(|b| b.is_ascii_digit())
    })
}

/// The findings for the keys in `text`, which starts at byte `base` of the
/// source; only the keys of [`counted_keys`].
fn keys_in(text: &str, base: u32, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    for (start, end) in counted_keys(text) {
        let key = &text[start..end];
        let message = if text[..start].ends_with("/rpc/") {
            format!(
                "This URL holds a key-shaped text ({key}) in its path; if it is a key, its \
                 secret travels with the code to everyone who can read it."
            )
        } else {
            format!(
                "This literal holds a key-shaped text ({key}); if it is a key, its secret \
                 travels with the code to everyone who can read it."
            )
        };
        let span = Span::new(base + start as u32, base + end as u32);
        out.extend(cx.finding(KEY_IN_URL, span, message, KEY_INSTEAD.to_string()));
    }
}

/// The advice of `ts/key-in-url`, with the way to silence a text that only
/// has the shape of a key.
const KEY_INSTEAD: &str = "Revoke this key, then read its replacement from an environment \
                           variable on a server and send it in the X-API-Key header, as Quant's \
                           documentation describes. If it is not a key, put // \
                           fusorlint-disable-next-line ts/key-in-url on the line before it.";

#[cfg(test)]
mod tests {
    use crate::ts::{file_signal, scan_script};
    use crate::{Finding, Position, Severity, Source};
    use std::path::{Path, PathBuf};

    const KEY: &str = "fk_canary0000000000.AbCdEfGh12345678";
    const SECRET: &str = "AbCdEfGh12345678";

    fn path_of(rel: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(rel)
    }

    /// The source of a fixture and the findings of `rule` in it, with the
    /// file's own signal.
    fn scan(rel: &str, rule: &str) -> (String, Vec<Finding>) {
        let path = path_of(rel);
        let src = std::fs::read_to_string(&path).unwrap();
        let signal = file_signal(&path, &src, &|p| std::fs::read_to_string(p).ok());
        let found = scan_script(&path, &src, &signal, &|_| true)
            .into_iter()
            .filter(|f| f.rule == rule)
            .collect();
        (src, found)
    }

    fn no_secret_anywhere(found: &[Finding]) {
        for f in found {
            assert!(!f.message.contains(SECRET), "{}", f.message);
            assert!(!f.instead.contains(SECRET), "{}", f.instead);
        }
    }

    /// Where each key in `src` starts and ends, as positions.
    fn key_positions(src: &str) -> Vec<(Position, Position)> {
        let mut out = Vec::new();
        for (n, line) in src.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for (at, _) in line.match_indices(KEY) {
                let col = line[..at].chars().count() as u32 + 1;
                let pos = |c| Position {
                    line: n as u32 + 1,
                    column: c,
                };
                out.push((pos(col), pos(col + KEY.len() as u32)));
            }
        }
        out
    }

    #[test]
    fn keys_in_strings_and_templates_are_flagged_over_the_key() {
        let (src, found) = scan("ts-key-in-url/flagged/client.ts", "ts/key-in-url");
        let got: Vec<(Position, Position)> = found.iter().map(|f| (f.start, f.end)).collect();
        let want = key_positions(&src);
        assert_eq!(want.len(), 4);
        assert_eq!(got, want, "{found:#?}");
        for f in &found {
            assert_eq!(f.severity, Severity::Error);
            assert!(matches!(f.source, Source::Docs(_)));
            assert!(f.message.contains("fk_canary0000000000.…"), "{}", f.message);
        }
        no_secret_anywhere(&found);
    }

    #[test]
    fn a_key_shaped_text_is_named_so_and_the_advice_says_how_to_silence_a_false_match() {
        // A dotted name in a query has the shape of a key as much as a key.
        let src = "const q = \"SELECT fk_canary0000000000.AbCdEfGh12345678 FROM t\";\n\
                   const u = \"https://g.example/rpc/fk_canary0000000000.AbCdEfGh12345678\";\n";
        let found = scan_script(Path::new("a.ts"), src, &Default::default(), &|id| {
            id == "ts/key-in-url"
        });
        assert_eq!(found.len(), 2, "{found:#?}");
        assert_eq!(
            found[0].message,
            "This literal holds a key-shaped text (fk_canary0000000000.…); if it is a key, its \
             secret travels with the code to everyone who can read it."
        );
        assert_eq!(
            found[1].message,
            "This URL holds a key-shaped text (fk_canary0000000000.…) in its path; if it is a \
             key, its secret travels with the code to everyone who can read it."
        );
        for f in &found {
            assert!(
                f.instead.ends_with(
                    "If it is not a key, put // fusorlint-disable-next-line ts/key-in-url on \
                     the line before it."
                ),
                "{}",
                f.instead
            );
        }
        let explain = crate::rules()
            .iter()
            .find(|r| r.id == "ts/key-in-url")
            .unwrap()
            .explain;
        assert!(
            explain.contains(
                "the ID and the secret each of at least 8 letters, digits, _ or -, and the \
                 secret holds a digit: an assumption of this tool"
            ),
            "{explain}"
        );
    }

    #[test]
    fn a_key_needs_no_import_signal() {
        let (src, found) = scan("ts-key-in-url/flagged/no-import.js", "ts/key-in-url");
        assert_eq!(
            found.iter().map(|f| (f.start, f.end)).collect::<Vec<_>>(),
            key_positions(&src)
        );
        no_secret_anywhere(&found);
    }

    #[test]
    fn look_alikes_of_a_key_are_clean() {
        let (_, found) = scan("ts-key-in-url/clean/look-alikes.ts", "ts/key-in-url");
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn an_escaped_character_before_the_key_keeps_the_range_on_the_key() {
        let src = "const u = \"a\\u0041/rpc/fk_canary0000000000.AbCdEfGh12345678\";\n";
        let found: Vec<Finding> = scan_script(Path::new("a.ts"), src, &Default::default(), &|id| {
            id == "ts/key-in-url"
        });
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(
            found[0].start,
            Position {
                line: 1,
                column: 24
            }
        );
        assert_eq!(
            found[0].end,
            Position {
                line: 1,
                column: 60
            }
        );
    }

    /// The source text a one-line finding covers.
    fn text_at<'s>(src: &'s str, f: &Finding) -> &'s str {
        assert_eq!(f.start.line, f.end.line, "{f:?}");
        let line = src.lines().nth(f.start.line as usize - 1).unwrap();
        let byte = |col: u32| {
            line.char_indices()
                .nth(col as usize - 1)
                .map_or(line.len(), |(b, _)| b)
        };
        &line[byte(f.start.column)..byte(f.end.column)]
    }

    /// Line, covered text and message of each finding.
    fn summary<'s>(src: &'s str, found: &[Finding]) -> Vec<(u32, &'s str)> {
        found
            .iter()
            .map(|f| (f.start.line, text_at(src, f)))
            .collect()
    }

    const PLAIN: &str = "ts/plain-http-transport";

    #[test]
    fn viem_http_given_an_endpoint_variable_is_flagged_at_info() {
        let (src, found) = scan("ts-plain-http-transport/flagged/viem.ts", PLAIN);
        assert_eq!(
            summary(&src, &found),
            [
                (3, "process.env.FUSION_RPC_URL"),
                (5, "url"),
                (6, "process.env[\"FUSION_URL\"]!"),
            ],
            "{found:#?}"
        );
        for (f, var) in found
            .iter()
            .zip(["FUSION_RPC_URL", "VITE_RPC_URL", "FUSION_URL"])
        {
            assert_eq!(f.severity, Severity::Info);
            assert!(f.message.contains(var), "{}", f.message);
            assert!(f.message.contains("viem"), "{}", f.message);
            // The advice names the header, and no package.
            assert_eq!(
                f.instead,
                "Keep the key out of the URL and send it in the X-API-Key header, as Quant's \
                 documentation prefers for servers."
            );
        }
    }

    #[test]
    fn json_rpc_provider_given_an_endpoint_variable_is_flagged() {
        let (src, found) = scan("ts-plain-http-transport/flagged/ethers.ts", PLAIN);
        assert_eq!(
            summary(&src, &found),
            [
                (3, "process.env.RPC_URL"),
                (4, "Deno.env.get(\"FUSION_ENDPOINT\")"),
            ],
            "{found:#?}"
        );
        assert!(found[1].message.contains("FUSION_ENDPOINT"));
    }

    #[test]
    fn plain_http_look_alikes_are_clean() {
        for rel in [
            "ts-plain-http-transport/clean/with-fusorkit.ts",
            "ts-plain-http-transport/clean/look-alikes.ts",
            "ts-plain-http-transport/clean/local-process.ts",
            "ts-plain-http-transport/clean/no-import.js",
        ] {
            let (_, found) = scan(rel, PLAIN);
            assert!(found.is_empty(), "{rel}: {found:#?}");
        }
    }

    #[test]
    fn a_const_is_followed_where_it_is_visible() {
        let (src, found) = scan("ts-plain-http-transport/flagged/beside-callback.ts", PLAIN);
        assert_eq!(
            summary(&src, &found),
            [(4, "url"), (7, "LATER_URL")],
            "{found:#?}"
        );
        let (src, found) = scan("ts-public-env-key/flagged/shorthand.ts", PUBLIC);
        assert_eq!(summary(&src, &found), [(5, "apiKey")], "{found:#?}");
    }

    #[test]
    fn a_type_parameter_does_not_hide_a_const() {
        // `url` the type lives beside `url` the value: `http(url)` reads the const.
        let src = "import { http } from \"viem\";\n\
                   const url = process.env.FUSION_RPC_URL;\n\
                   export function g<url>() { return http(url); }\n\
                   export type Box<url> = { u: url };\n";
        let signal = crate::ts::Signal {
            viem: true,
            ..Default::default()
        };
        let found = scan_script(Path::new("a.ts"), src, &signal, &|id| id == PLAIN);
        assert_eq!(summary(src, &found), [(3, "url")], "{found:#?}");
    }

    #[test]
    fn a_parameter_that_hides_the_const_is_clean() {
        for (rel, rule) in [
            (
                "ts-plain-http-transport/clean/shadowing-parameter.ts",
                PLAIN,
            ),
            ("ts-public-env-key/clean/shadowing-parameter.ts", PUBLIC),
        ] {
            let (_, found) = scan(rel, rule);
            assert!(found.is_empty(), "{rel}: {found:#?}");
        }
    }

    #[test]
    fn a_variable_named_as_a_key_is_no_endpoint_for_the_plain_transport_rule() {
        let src = "import { http } from \"viem\";\n\
                   export const a = http(process.env.FUSION_RPC_URL);\n\
                   export const b = http(`https://rpc.example/rpc/${process.env.NEXT_PUBLIC_FUSION_API_KEY}`);\n\
                   export const c = http(process.env.FUSION_KEYSTORE_URL);\n\
                   export const d = http(process.env.FUSION_SECRET);\n\
                   export const e = http(process.env.FUSION_TOKEN_RPC_URL);\n\
                   export const f = http(process.env.FUSION_APIKEY);\n\
                   export const g = http(process.env.FUSION_KEYS);\n\
                   export const h = http(process.env.FUSION_KEY);\n";
        let signal = crate::ts::Signal {
            viem: true,
            ..Default::default()
        };
        let found = scan_script(Path::new("a.ts"), src, &signal, &|_| true);
        let mut got: Vec<(u32, &str)> = found.iter().map(|f| (f.start.line, f.rule)).collect();
        got.sort_unstable();
        assert_eq!(got, [(2, PLAIN), (3, PUBLIC), (4, PLAIN)], "{found:#?}");
    }

    #[test]
    fn a_variable_named_as_a_key_put_into_the_url_is_flagged() {
        let src = "import { http } from \"viem\";\n\
                   import { JsonRpcProvider } from \"ethers\";\n\
                   export const a = http(`https://gw.example/rpc/${process.env.FUSION_API_KEY}`);\n\
                   export const b = new JsonRpcProvider(`https://gw.example/rpc/${process.env.FUSION_API_KEY}`);\n\
                   export const c = http(\"https://gw.example/rpc/\" + process.env.FUSION_SECRET);\n\
                   const url = `https://gw.example/rpc/${process.env.FUSION_TOKEN}`;\n\
                   export const d = http(url);\n\
                   export const e = http(process.env.FUSION_API_KEY);\n\
                   export const f = http(`https://gw.example/rpc/${process.env.VITE_FUSION_API_KEY}`);\n\
                   export const g = http(process.env.FUSION_API_KEY ?? \"\");\n\
                   const key = process.env.FUSION_API_KEY;\n\
                   export const h = http(`https://gw.example/rpc/${key}`);\n";
        let path = Path::new("a.ts");
        let signal = file_signal(path, src, &|_| None);
        let found = scan_script(path, src, &signal, &|_| true);
        let mut got: Vec<(u32, &str)> = found.iter().map(|f| (f.start.line, f.rule)).collect();
        got.sort_unstable();
        assert_eq!(
            got,
            [
                (3, PLAIN),
                (4, PLAIN),
                (5, PLAIN),
                (7, PLAIN),
                (9, PUBLIC),
                (12, PLAIN)
            ],
            "{found:#?}"
        );
        let plain: Vec<&Finding> = found.iter().filter(|f| f.rule == PLAIN).collect();
        for (f, var) in plain.iter().zip([
            "FUSION_API_KEY",
            "FUSION_API_KEY",
            "FUSION_SECRET",
            "FUSION_TOKEN",
            "FUSION_API_KEY",
        ]) {
            assert!(
                f.message.contains(&format!("with {var} put into it")),
                "{}",
                f.message
            );
            assert!(f.instead.contains("X-API-Key header"), "{}", f.instead);
            assert_eq!(f.severity, Severity::Info);
        }
        assert!(plain[0].message.starts_with("viem's http transport"));
        assert!(plain[1].message.starts_with("This ethers JsonRpcProvider"));
    }

    #[test]
    fn a_variable_name_that_is_not_an_identifier_is_not_read() {
        let src = "import { http } from \"viem\";\n\
                   export const t = http(process.env[\"FUSION_fk_canary0000000000.AbCdEfGh12345678\"]);\n\
                   export const u = http(process.env[\"FUSION RPC_URL\"]);\n";
        let signal = crate::ts::Signal {
            viem: true,
            ..Default::default()
        };
        let found = scan_script(Path::new("a.ts"), src, &signal, &|_| true);
        assert!(found.iter().all(|f| f.rule != PLAIN), "{found:#?}");
        for f in &found {
            assert!(!format!("{f:?}").contains(SECRET), "{f:#?}");
        }
    }

    const PUBLIC: &str = "ts/public-env-key";

    #[test]
    fn public_key_variables_reaching_a_transport_are_flagged() {
        let (src, found) = scan("ts-public-env-key/flagged/app.ts", PUBLIC);
        assert_eq!(
            summary(&src, &found),
            [
                (6, "process.env.NEXT_PUBLIC_FUSION_API_KEY!"),
                (9, "key"),
                (10, "key"),
                (11, "process.env.REACT_APP_FUSION_KEY_URL"),
                (12, "process.env.PUBLIC_RPC_KEY"),
            ],
            "{found:#?}"
        );
        let vars = [
            ("NEXT_PUBLIC_FUSION_API_KEY", "fusorkit's fusionHttp"),
            ("VITE_API_KEY", "viem's http"),
            ("VITE_API_KEY", "fusorkit's fusionHttp"),
            ("REACT_APP_FUSION_KEY_URL", "JsonRpcProvider"),
            ("PUBLIC_RPC_KEY", "fusorkit's fusionHttp"),
        ];
        for (f, (var, what)) in found.iter().zip(vars) {
            assert_eq!(f.severity, Severity::Warning);
            assert!(f.message.contains(var), "{}", f.message);
            assert!(f.message.contains(what), "{}", f.message);
        }
    }

    #[test]
    fn a_public_key_anywhere_in_the_arguments_of_a_gateway_transport_is_flagged() {
        let (src, found) = scan("ts-public-env-key/flagged/transports.ts", PUBLIC);
        assert_eq!(
            summary(&src, &found),
            [
                (6, "process.env.VITE_FUSION_API_KEY!"),
                (8, "process.env.NEXT_PUBLIC_WS_KEYS"),
                (9, "process.env.PUBLIC_APIKEY"),
            ],
            "{found:#?}"
        );
        for (f, what) in found
            .iter()
            .zip(["viem's http", "viem's webSocket", "WebSocketProvider"])
        {
            assert!(f.message.contains(what), "{}", f.message);
        }
    }

    #[test]
    fn public_env_key_look_alikes_are_clean() {
        for rel in [
            "ts-public-env-key/clean/look-alikes.ts",
            "ts-public-env-key/clean/other-module.ts",
        ] {
            let (_, found) = scan(rel, PUBLIC);
            assert!(found.is_empty(), "{rel}: {found:#?}");
        }
    }

    /// Every script under the fixtures, recursively.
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

    #[test]
    fn the_quick_look_finds_a_transport_wherever_the_full_walk_does() {
        let mut files = Vec::new();
        scripts(&path_of(""), &mut files);
        let mut with_sites = 0;
        for path in &files {
            let src = std::fs::read_to_string(path).unwrap();
            let signal = file_signal(path, &src, &|p| std::fs::read_to_string(p).ok());
            let alloc = oxc_allocator::Allocator::default();
            let ret = oxc_parser::Parser::new(&alloc, &src, crate::ts::source_type(path)).parse();
            if ret.panicked || !ret.errors.is_empty() {
                continue;
            }
            let scope = crate::ts::Scope::build(&ret.program);
            let lines = crate::LineIndex::new(&src);
            let cx = crate::ts::RuleCx {
                path,
                lines: &lines,
                signal: &signal,
                scope: &scope,
                enabled: &|_| true,
            };
            let sites = super::transport_sites(&ret.program, &cx);
            if !sites.is_empty() {
                with_sites += 1;
                assert!(
                    super::may_have_transports(&ret.program, &cx),
                    "{}",
                    path.display()
                );
            }
        }
        assert!(
            files.len() > 60 && with_sites > 10,
            "{} {with_sites}",
            files.len()
        );
    }

    #[test]
    fn the_fixtures_of_one_rule_give_no_finding_of_the_others() {
        for (rel, own) in [
            ("ts-key-in-url/flagged/client.ts", "ts/key-in-url"),
            ("ts-plain-http-transport/flagged/viem.ts", PLAIN),
            ("ts-plain-http-transport/flagged/ethers.ts", PLAIN),
            ("ts-public-env-key/flagged/app.ts", PUBLIC),
        ] {
            let path = path_of(rel);
            let src = std::fs::read_to_string(&path).unwrap();
            let signal = file_signal(&path, &src, &|p| std::fs::read_to_string(p).ok());
            let found = scan_script(&path, &src, &signal, &|_| true);
            assert!(found.iter().all(|f| f.rule == own), "{rel}: {found:#?}");
        }
    }
}
