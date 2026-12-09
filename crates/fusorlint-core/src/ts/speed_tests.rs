//! Hostile input: the linter runs on other people's code, so long chains,
//! wide types and huge files must each be read in bounded time and give a
//! sane answer.
//!
//! Each bound is at least five times what the case takes on a developer's
//! machine, in the build it runs in. The heaviest cases are ignored in the
//! normal run, each with a smaller version that is not; run them with
//! `cargo test --release -- --ignored`.

use super::{file_signal, scan_script, Signal};
use crate::Finding;
use std::path::Path;
use std::time::{Duration, Instant};

/// The most a case may take: `release` milliseconds in a release build,
/// `debug` in a debug build.
fn bound(release: u64, debug: u64) -> Duration {
    Duration::from_millis(if cfg!(debug_assertions) {
        debug
    } else {
        release
    })
}

fn every_library() -> Signal {
    Signal {
        viem: true,
        ethers: true,
        hardhat: true,
        fusorkit: false,
        neighbours: Vec::new(),
    }
}

/// The stack of a program's main thread on Linux. The parser and the walks
/// of the syntax tree recurse as deep as expressions nest, and a debug build
/// needs more than the two megabytes of a test thread for a chain of 4,000
/// calls.
const MAIN_STACK: usize = 8 * 1024 * 1024;

/// Runs `f` on a thread with the stack of a main thread.
fn on_main_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(MAIN_STACK)
            .spawn_scoped(s, f)
            .expect("a thread")
            .join()
            .expect("the scan finished")
    })
}

/// Scans `src` with every rule on, and the time it took.
fn scan_timed(src: &str, signal: &Signal) -> (Vec<Finding>, Duration) {
    on_main_stack(|| {
        let start = Instant::now();
        let out = scan_script(Path::new("hostile.ts"), src, signal, &|_| true);
        (out, start.elapsed())
    })
}

/// Scans `src` with every rule on and checks the time against `limit`.
fn timed(what: &str, src: &str, signal: &Signal, limit: Duration) -> Vec<Finding> {
    let (out, took) = scan_timed(src, signal);
    eprintln!("{what}: {took:?}");
    assert!(took < limit, "{what}: {took:?} against {limit:?}");
    out
}

fn rules_of(out: &[Finding]) -> Vec<&'static str> {
    let mut r: Vec<&'static str> = out.iter().map(|f| f.rule).collect();
    r.sort_unstable();
    r
}

#[test]
fn a_long_chain_of_connect_calls() {
    let chain = ".connect(s)".repeat(4000);
    let src = format!(
        "import {{ Contract }} from \"ethers\";\n\
         const c = new Contract(a, abi, p){chain};\nc.on(\"Transfer\", f);\n"
    );
    let out = timed("connect chain", &src, &every_library(), bound(50, 500));
    assert_eq!(rules_of(&out), ["ts/unlisted-action"], "{out:#?}");
    assert_eq!(out[0].start.line, 3);
}

#[test]
fn a_long_chain_of_ordinary_calls() {
    let chain = ".then(f)".repeat(4000);
    let src =
        format!("import {{ http }} from \"viem\";\nconst c = make(){chain};\nc.getLogs({{}});\n");
    let out = timed("call chain", &src, &every_library(), bound(50, 500));
    // `c` holds a chain too long to read to its root, which gives nothing.
    assert!(out.is_empty(), "{out:#?}");
    // A chain of calls that are themselves actions on an unknown receiver:
    // those within the cap fire, two links to a call, and the rest do not.
    let chain = ".getLogs({})".repeat(4000);
    let src = format!("import {{ http }} from \"viem\";\nmake(){chain};\n");
    let out = timed("action chain", &src, &every_library(), bound(50, 1_000));
    assert_eq!(out.len(), super::calls::CHAIN_LINKS / 2);
}

#[test]
fn a_long_chain_of_assignments() {
    let mut src = String::from(
        "import { EventEmitter } from \"events\";\nimport { http } from \"viem\";\n\
         let n0 = new EventEmitter();\n",
    );
    for i in 1..5000 {
        src.push_str(&format!("let n{i} = n{};\n", i - 1));
    }
    src.push_str("n1.getLogs({});\nn100.getLogs({});\nn4999.getLogs({});\n");
    let out = timed(
        "assignment chain",
        &src,
        &every_library(),
        bound(100, 1_000),
    );
    // Near the start the name is plainly something else; too far to follow,
    // the query gives up, which gives no finding either.
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn many_different_bindings_of_one_name() {
    let src: String = (0..20_000).map(|i| format!("x=new A{i};\n")).collect();
    let out = timed(
        "different bindings",
        &src,
        &every_library(),
        bound(250, 2_000),
    );
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn a_name_bound_differently_in_many_functions() {
    let mut src = String::from("import { http } from \"viem\";\n");
    for i in 0..4000 {
        src.push_str(&format!(
            "function f{i}() {{ const x = new K{i}(); x.getLogs({{}}); }}\n"
        ));
    }
    let out = timed("rebound name", &src, &every_library(), bound(500, 5_000));
    // More bindings than one query may read: the query gives up at each
    // call, which gives no finding.
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn many_calls_through_a_wide_object_type() {
    let members: String = (0..5000).map(|i| format!("m{i}: PublicClient; ")).collect();
    let calls: String = (0..5000)
        .map(|i| format!("deps.m{i}.getLogs({{}});\n"))
        .collect();
    let src = format!(
        "import {{ http, type PublicClient }} from \"viem\";\n\
         function f(deps: {{ {members}}}) {{\n{calls}}}\n"
    );
    let out = timed(
        "wide object type",
        &src,
        &every_library(),
        bound(250, 2_500),
    );
    assert_eq!(out.len(), 5000);
}

/// Ten aliases, each a union of thirty references to the next, the last a
/// client type.
fn wide_aliases() -> String {
    alias_chain(10, 30).replace(
        "import type",
        "import { Contract } from \"ethers\";\nimport type",
    )
}

/// `count` aliases `A0`, `A1`, ..., each a union of `width` references to
/// the next, the last a union of viem's `PublicClient`, after its import.
pub(super) fn alias_chain(count: usize, width: usize) -> String {
    let mut src = String::from("import type { PublicClient } from \"viem\";\n");
    for i in 0..count {
        let next = if i + 1 == count {
            "PublicClient".to_string()
        } else {
            format!("A{}", i + 1)
        };
        src.push_str(&format!(
            "type A{i} = {};\n",
            vec![next.as_str(); width].join(" | ")
        ));
    }
    src
}

#[test]
fn many_calls_on_a_value_typed_through_wide_aliases() {
    let mut src = wide_aliases();
    src.push_str("function f(x: A0) {\n");
    for _ in 0..2000 {
        src.push_str("  x.on(\"Transfer\", g);\n");
    }
    src.push_str("}\n");
    let out = timed("wide aliases", &src, &every_library(), bound(100, 1_000));
    // `on` fires only on a client: each call site sees the client type.
    assert_eq!(out.len(), 2000);
    assert!(out.iter().all(|f| f.rule == "ts/unlisted-action"));
}

#[test]
fn a_member_chain_two_thousand_deep() {
    let chain = ".b".repeat(2000);
    let src = format!("import {{ http }} from \"viem\";\nconst a = {{}};\na{chain}.getLogs({{}});\nx{chain}.getLogs({{}});\n");
    let out = timed("member chain", &src, &every_library(), bound(50, 500));
    // A member of a literal is something else; of an unknown name, unknown.
    assert_eq!(rules_of(&out), ["ts/unlisted-action"], "{out:#?}");
    assert_eq!(out[0].start.line, 4);
}

#[test]
fn many_strings_that_hold_a_key() {
    let mut src = String::new();
    for i in 0..2000 {
        src.push_str(&format!(
            "const u{i} = \"https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678\";\n"
        ));
    }
    let out = timed("key strings", &src, &every_library(), bound(50, 500));
    assert_eq!(out.len(), 2000);
    for f in &out {
        assert_eq!(f.rule, "ts/key-in-url");
        assert!(!f.message.contains("AbCdEfGh12345678"));
    }
}

/// A minified bundle: one line of `size` bytes of dense code (calls, member
/// accesses, small functions, short strings, one with a non-ASCII letter),
/// with a call of an action now and then. Gives the source, how many actions
/// it calls, and the column of the last one.
fn bundle(size: usize) -> (String, usize, usize) {
    let ordinary = "var r=e.then(function(t){return t.json()}).catch(n),\
                    s=[1,2,3].map(function(x){return x*2}),\
                    u=o.a.b(\"é\",{k:i.c[0],v:function(){return this.v}});";
    let action = "c.getLogs({});";
    let mut line = String::new();
    let mut count = 0;
    let mut last = 0;
    let mut chars = 0;
    let piece = ordinary.repeat(20);
    let piece_chars = piece.chars().count();
    while line.len() < size {
        line.push_str(&piece);
        chars += piece_chars;
        last = chars + 3;
        line.push_str(action);
        chars += action.len();
        count += 1;
    }
    (
        format!("import {{ http }} from \"viem\";\n{line}\n"),
        count,
        last,
    )
}

/// Scans a bundle of `size` bytes and checks its answer; gives the time.
fn scan_bundle(size: usize) -> Duration {
    let (src, count, last) = bundle(size);
    let (out, took) = scan_timed(&src, &every_library());
    eprintln!("bundle of {size} bytes: {took:?}");
    assert_eq!(out.len(), count);
    assert!(out.iter().all(|f| f.rule == "ts/unlisted-action"));
    let max = out.iter().map(|f| f.start.column).max().unwrap();
    assert_eq!(max as usize, last);
    took
}

#[test]
fn a_long_line_of_dense_code() {
    let took = scan_bundle(256 * 1024);
    assert!(took < bound(250, 3_000), "{took:?}");
}

#[test]
#[ignore = "heavy: run with cargo test --release -- --ignored"]
fn a_two_megabyte_line_of_dense_code_and_twice_that() {
    let two = scan_bundle(2 * 1024 * 1024);
    assert!(two < bound(500, 5_000), "{two:?}");
    let four = scan_bundle(4 * 1024 * 1024);
    assert!(four * 10 < two * 25, "2 MB: {two:?}, 4 MB: {four:?}");
}

#[test]
fn three_hundred_relative_imports() {
    let mut src = String::new();
    for i in 0..300 {
        src.push_str(&format!("import {{ c{i} }} from \"./m{i}\";\n"));
    }
    for i in 0..300 {
        src.push_str(&format!("c{i}.getLogs({{}});\n"));
    }
    let neighbour = "import { createPublicClient, http } from \"viem\";\n\
                     export const client = createPublicClient({ transport: http() });\n";
    let path = Path::new("src/main.ts");
    let start = Instant::now();
    let signal = file_signal(path, &src, &|p: &Path| {
        p.extension()
            .is_some_and(|e| e == "ts")
            .then(|| neighbour.to_string())
    });
    let out = scan_script(path, &src, &signal, &|_| true);
    let took = start.elapsed();
    eprintln!("relative imports: {took:?}");
    assert!(took < bound(50, 500), "relative imports: {took:?}");
    assert_eq!(signal.neighbours.len(), 300);
    assert_eq!(out.len(), 300, "{:#?}", &out[..out.len().min(3)]);
}
