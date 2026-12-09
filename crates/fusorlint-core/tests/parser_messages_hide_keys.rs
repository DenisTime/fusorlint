//! A message that comes from a parser shows no piece of a key's secret,
//! whatever the spelling of the key in the broken file.

use fusorlint_core::cfg::{scan_foundry_toml, scan_hardhat_config};
use fusorlint_core::config::load_config;
use fusorlint_core::sol::scan_solidity;
use fusorlint_core::ts::{scan_script, Signal};
use fusorlint_core::Finding;
use std::path::Path;

const KEYED_DIR: &str = "/tmp/fk_canary0000000000.AbCdEfGh12345678";

/// No 8-character window of the secret, nor of the secret less its first
/// character (what is left after an escape such as `\x41`).
fn no_piece_of_the_secret(input: &str, text: &str) {
    for secret in ["AbCdEfGh12345678", "bCdEfGh12345678"] {
        for piece in secret.as_bytes().windows(8) {
            let piece = std::str::from_utf8(piece).unwrap();
            assert!(
                !text.contains(piece),
                "`{piece}` shown for the input {input:?}:\n{text}"
            );
        }
    }
}

fn every_form_of(input: &str, found: &[Finding]) {
    assert!(
        found.iter().any(|f| f.rule == "parse-error"),
        "no parse error for {input:?}: {found:#?}"
    );
    for f in found {
        for text in [
            format!("{f:?}"),
            format!("{f:#?}"),
            serde_json::to_string(f).unwrap(),
            serde_json::to_string_pretty(f).unwrap(),
            f.display_path(),
            f.message.clone(),
            f.instead.clone(),
        ] {
            no_piece_of_the_secret(input, &text);
        }
    }
}

/// Broken scripts, each with the name of the file it is read from.
fn typescript_cases() -> &'static [(&'static str, &'static str)] {
    &[
        // Plain.
        ("a.ts", "const s = \"fk_canary0000000000.AbCdEfGh12345678\n"),
        (
            "a.ts",
            "let a = 1 \"fk_canary0000000000.AbCdEfGh12345678\";\n",
        ),
        // An escape after the dot.
        (
            "a.ts",
            "const s = \"fk_canary0000000000.\\x41bCdEfGh12345678\n",
        ),
        (
            "a.ts",
            "let a = 1 \"fk_canary0000000000.\\x41bCdEfGh12345678\";\n",
        ),
        (
            "a.ts",
            "let a = (`fk_canary0000000000.\\x41bCdEfGh12345678`;\n",
        ),
        (
            "a.ts",
            "let a = 1 \"fk_canary0000000000.\\u{41}bCdEfGh12345678\";\n",
        ),
        // Split over a line continuation.
        (
            "a.ts",
            "let a = 1 \"fk_canary0000000000.AbCd\\\nEfGh12345678\";\n",
        ),
        // Nested quotes of each kind.
        (
            "a.ts",
            "let a = 1 \"'fk_canary0000000000.\\x41bCdEfGh12345678'\";\n",
        ),
        (
            "a.ts",
            "let a = 1 '`fk_canary0000000000.\\x41bCdEfGh12345678`';\n",
        ),
        (
            "a.ts",
            "let a = (`\"fk_canary0000000000.\\x41bCdEfGh12345678\"`;\n",
        ),
        (
            "a.ts",
            "let a = 1 'it\\'s fk_canary0000000000.\\x41bCdEfGh12345678';\n",
        ),
        (
            "a.ts",
            "let a = 1 \"a'b fk_canary0000000000.\\x41bCdEfGh12345678\";\n",
        ),
        // JSX tags.
        (
            "a.tsx",
            "const a = <fk_canary0000000000.AbCdEfGh12345678></div>;\n",
        ),
        (
            "a.tsx",
            "const a = <fk_canary0000000000.AbCdEfGh12345678>\n",
        ),
        (
            "a.tsx",
            "const a = <div>it's fk_canary0000000000.AbCdEfGh12345678</span>;\n",
        ),
        // JSX names in other spellings, and closing-tag mismatches.
        (
            "a.tsx",
            "const a = <fk_canary0000000000.\\x41bCdEfGh12345678></div>;\n",
        ),
        (
            "a.jsx",
            "const a = <fk_canary0000000000.\\x41bCdEfGh12345678></div>;\n",
        ),
        (
            "a.tsx",
            "const a = <fk_canary0000000000.\\u0041bCdEfGh12345678></div>;\n",
        ),
        (
            "a.jsx",
            "const a = <fk_canary0000000000.\\u0041bCdEfGh12345678></div>;\n",
        ),
        (
            "a.tsx",
            "const a = <fk_canary0000000000:AbCdEfGh12345678></div>;\n",
        ),
        (
            "a.jsx",
            "const a = <fk_canary0000000000:AbCdEfGh12345678></div>;\n",
        ),
        (
            "a.tsx",
            "const a = <fk_canary0000000000 . AbCdEfGh12345678></div>;\n",
        ),
        (
            "a.jsx",
            "const a = <fk_canary0000000000 . AbCdEfGh12345678></div>;\n",
        ),
        ("a.tsx", "const a = <AbCdEfGh12345678></div>;\n"),
        ("a.jsx", "const a = <AbCdEfGh12345678></div>;\n"),
        ("a.tsx", "const a = <div></AbCdEfGh12345678>;\n"),
        ("a.jsx", "const a = <div></AbCdEfGh12345678>;\n"),
        (
            "a.tsx",
            "const a = <a.b></fk_canary0000000000:AbCdEfGh12345678>;\n",
        ),
        (
            "a.jsx",
            "const a = <a.b></fk_canary0000000000:AbCdEfGh12345678>;\n",
        ),
        // Identifiers.
        ("a.ts", "let fk_canary0000000000.AbCdEfGh12345678 = 1;\n"),
        ("a.ts", "class fk_canary0000000000.AbCdEfGh12345678 {}\n"),
        (
            "a.ts",
            "let x = fk_canary0000000000.\\u0041bCdEfGh12345678 +;\n",
        ),
        ("a.ts", "fk_canary0000000000.AbCdEfGh12345678(;\n"),
        (
            "a.ts",
            "class A { #fk_canary0000000000.AbCdEfGh12345678 }\n",
        ),
        // Comments.
        (
            "a.ts",
            "// fk_canary0000000000.AbCdEfGh12345678\nconst = ;\n",
        ),
        ("a.ts", "/* fk_canary0000000000.AbCdEfGh12345678\n"),
        // Elsewhere.
        (
            "a.ts",
            "import x from \"fk_canary0000000000.\\x41bCdEfGh12345678\" extra;\n",
        ),
        (
            "a.ts",
            "const o = { \"fk_canary0000000000.\\x41bCdEfGh12345678\": };\n",
        ),
        (
            "a.ts",
            "let r = /fk_canary0000000000.\\x41bCdEfGh12345678/zz;\n",
        ),
    ]
}

#[test]
fn typescript_parse_errors_show_no_piece_of_a_key() {
    let cases = typescript_cases();
    assert!(cases.len() >= 20);
    for (name, src) in cases {
        let path = Path::new(KEYED_DIR).join(name);
        let found = scan_script(&path, src, &Signal::default(), &|_| true);
        every_form_of(src, &found);
    }
}

/// The same broken scripts, read as a Hardhat configuration: JSX goes to
/// `hardhat.config.js`, where the parser reads it, the rest to
/// `hardhat.config.ts`.
#[test]
fn hardhat_config_parse_errors_show_no_piece_of_a_key() {
    let mut cases: Vec<(&str, &str)> = typescript_cases()
        .iter()
        .map(|(name, src)| {
            let config = if name.ends_with("x") {
                "hardhat.config.js"
            } else {
                "hardhat.config.ts"
            };
            (config, *src)
        })
        .collect();
    cases.extend([
        (
            "hardhat.config.ts",
            "export default { networks: { fusion: { url: \"fk_canary0000000000.AbCdEfGh12345678\n",
        ),
        (
            "hardhat.config.js",
            "module.exports = { networks: { fusion: { url: \
             `fk_canary0000000000.\\x41bCdEfGh12345678` } } }\n}\n",
        ),
        (
            "hardhat.config.ts",
            "export default { solidity: { settings: { evmVersion: \
             \"fk_canary0000000000.\\u{41}bCdEfGh12345678\" extra } } };\n",
        ),
    ]);
    for (name, src) in &cases {
        let path = Path::new(KEYED_DIR).join(name);
        let found = scan_hardhat_config(&path, src, &|_| true);
        every_form_of(src, &found);
    }
}

#[test]
fn foundry_toml_parse_errors_show_no_piece_of_a_key() {
    let sources: &[&str] = &[
        // Plain.
        "[profile.default]\nsrc = \"fk_canary0000000000.AbCdEfGh12345678\n",
        "[profile.default]\nfork_url = \"fk_canary0000000000.AbCdEfGh12345678\" extra\n",
        "x = 'fk_canary0000000000.AbCdEfGh12345678' 'y'\n",
        "x = fk_canary0000000000.AbCdEfGh12345678\n",
        "x = { key = \"fk_canary0000000000.AbCdEfGh12345678\" \n",
        // An escape after the dot.
        "[profile.default]\nsrc = \"fk_canary0000000000.\\x41bCdEfGh12345678\"\n",
        "x = [\"fk_canary0000000000.\\u0041bCdEfGh12345678\"\n",
        "[rpc_endpoints]\nfusion = \"https://g.example/rpc/fk_canary0000000000.\\x41bCdEfGh12345678\"\n",
        // Split over a line continuation.
        "fork_url = \"fk_canary0000000000.AbCd\\\nEfGh12345678\"\n",
        "x = \"\"\"fk_canary0000000000.AbCd\\\n  EfGh12345678\"\"\" y\n",
        "evm_version = '''fk_canary0000000000.\nAbCdEfGh12345678\n",
        // Nested quotes of each kind.
        "x = \"a'b\\\"fk_canary0000000000.\\u0041bCdEfGh12345678\" z\n",
        "x = '''it's \"fk_canary0000000000.AbCdEfGh12345678\"''' z\n",
        "x = \"\"\"`fk_canary0000000000.\\u0041bCdEfGh12345678`\"\"\" z\n",
        // Dotted keys and table names.
        "fk_canary0000000000.AbCdEfGh12345678\n",
        "fk_canary0000000000.AbCdEfGh12345678 = \n",
        "[fk_canary0000000000.AbCdEfGh12345678\n",
        "[[fk_canary0000000000.AbCdEfGh12345678]\n",
        "[\"fk_canary0000000000.\\u0041bCdEfGh12345678\"\n",
        "\"fk_canary0000000000.\\u0041bCdEfGh12345678\" = \n",
        // Duplicates whose name is the bare secret.
        "AbCdEfGh12345678 = 1\nAbCdEfGh12345678 = 2\n",
        "[profile.AbCdEfGh12345678]\n[profile.AbCdEfGh12345678]\n",
        // Comments.
        "# fk_canary0000000000.AbCdEfGh12345678\nevm_version = \n",
    ];
    assert!(sources.len() >= 20);
    for src in sources {
        let path = Path::new(KEYED_DIR).join("foundry.toml");
        let found = scan_foundry_toml(&path, src, &|_| true);
        every_form_of(src, &found);
    }
}

#[test]
fn solidity_parse_errors_show_no_piece_of_a_key() {
    let bodies: &[&str] = &[
        // Plain.
        "string s = \"fk_canary0000000000.AbCdEfGh12345678\n",
        "uint x = 5 \"fk_canary0000000000.AbCdEfGh12345678\";",
        // An escape after the dot.
        "string s = \"fk_canary0000000000.\\x41bCdEfGh12345678\n",
        "uint x = 5 \"fk_canary0000000000.\\x41bCdEfGh12345678\";",
        "uint x = 5 \"fk_canary0000000000.\\u0041bCdEfGh12345678\";",
        "uint x = 5 'fk_canary0000000000.\\x41bCdEfGh12345678';",
        "uint x = 5 unicode\"fk_canary0000000000.\\x41bCdEfGh12345678\";",
        // Split over a line continuation.
        "uint x = 5 \"fk_canary0000000000.AbCd\\\nEfGh12345678\";",
        // Nested quotes of each kind.
        "uint x = 5 \"'fk_canary0000000000.\\x41bCdEfGh12345678'\";",
        "uint x = 5 \"'fk_canary0000000000.\\x41bCdEfGh12345678\";",
        "uint x = 5 \"a'b fk_canary0000000000.\\x41bCdEfGh12345678\";",
        "uint x = 5 unicode\"'fk_canary0000000000.\\x41bCdEfGh12345678'\";",
        "uint x = 5 '\"fk_canary0000000000.\\x41bCdEfGh12345678\"';",
        "uint x = 5 \"`fk_canary0000000000.\\x41bCdEfGh12345678`\";",
        // Identifiers.
        "uint fk_canary0000000000.AbCdEfGh12345678;",
        "uint x = fk_canary0000000000.AbCdEfGh12345678 +;",
        "event E(uint fk_canary0000000000.AbCdEfGh12345678);",
        "function f() public { fk_canary0000000000.AbCdEfGh12345678 x y; }",
        // Comments.
        "// fk_canary0000000000.AbCdEfGh12345678\n uint x = ;",
        "/* fk_canary0000000000.AbCdEfGh12345678\n",
        // Elsewhere.
        "bytes b = hex\"AbCdEfGh12345678\";",
        "function f() public { assembly { let x := \"fk_canary0000000000.\\x41bCdEfGh12345678\" 1 } }",
    ];
    let whole: &[&str] = &[
        "contract fk_canary0000000000.AbCdEfGh12345678 {}\n",
        "import \"fk_canary0000000000.\\x41bCdEfGh12345678\" as;\n",
        "import {a} fk_canary0000000000.AbCdEfGh12345678 \"x\";\n",
        "fk_canary0000000000.AbCdEfGh12345678 x y;\n",
    ];
    let sources: Vec<String> = bodies
        .iter()
        .map(|b| format!("contract C {{ {b} }}\n"))
        .chain(whole.iter().map(|s| s.to_string()))
        .collect();
    assert!(sources.len() >= 20);
    for src in &sources {
        let path = Path::new(KEYED_DIR).join("C.sol");
        let found = scan_solidity(&path, src, &|_| true);
        every_form_of(src, &found);
    }
}

#[test]
fn configuration_errors_show_no_piece_of_a_key() {
    let bodies: &[&str] = &[
        // Plain.
        "api_key = \"fk_canary0000000000.AbCdEfGh12345678\"\n",
        "include_tests = \"fk_canary0000000000.AbCdEfGh12345678\"\n",
        "include_tests = 'fk_canary0000000000.AbCdEfGh12345678'\n",
        "exclude = [\"fk_canary0000000000.AbCdEfGh12345678\n",
        "exclude = [\"fk_canary0000000000.AbCd\" \"EfGh12345678\"]\n",
        // An escape after the dot.
        "include = \"fk_canary0000000000.\\u0041bCdEfGh12345678\"\n",
        "exclude = [\"fk_canary0000000000.\\x41bCdEfGh12345678\"]\n",
        "exclude = [\"fk_canary0000000000.\\u0041bCdEfGh12345678\"\n",
        "include = [1, \"fk_canary0000000000.\\u0041bCdEfGh12345678\"]\n",
        // Split over a line continuation.
        "include_tests = true\nexclude = [\"\"\"fk_canary0000000000.AbCd\\\nEfGh12345678\"\"\"\n",
        "include_tests = \"\"\"fk_canary0000000000.AbCd\\\n   EfGh12345678\"\"\"\n",
        // Nested quotes of each kind.
        "include_tests = \"a'b\\\"fk_canary0000000000.\\u0041bCdEfGh12345678\"\n",
        "include_tests = '''it's \"fk_canary0000000000.AbCdEfGh12345678\"'''\n",
        "include_tests = \"\"\"`fk_canary0000000000.\\u0041bCdEfGh12345678`\"\"\"\n",
        // Dotted keys.
        "fk_canary0000000000.AbCdEfGh12345678 = 1\n",
        "[rules]\nfk_canary0000000000.AbCdEfGh12345678 = \"off\"\n",
        "[rules]\n\"ts/multicall\".fk_canary0000000000.AbCdEfGh12345678 = \"off\"\n",
        "[rules]\n\"ts/multicall\" = { fk_canary0000000000 = \"AbCdEfGh12345678\" }\n",
        "fk_canary0000000000.AbCdEfGh12345678\n",
        // Severities.
        "[rules]\n\"ts/multicall\" = \"fk_canary0000000000.\\u0041bCdEfGh12345678\"\n",
        "[rules]\n\"ts/multicall\" = \"\"\"fk_canary0000000000.AbCd\\\n  EfGh12345678\"\"\"\n",
        // Table names.
        "[rules.fk_canary0000000000]\nAbCdEfGh12345678 = \"off\"\n",
        "[fk_canary0000000000.AbCdEfGh12345678]\n",
        "[\"fk_canary0000000000.\\u0041bCdEfGh12345678\"]\n",
        "[[fk_canary0000000000.AbCdEfGh12345678]]\n",
        // Comments.
        "# fk_canary0000000000.AbCdEfGh12345678\ninclude = [\n",
        // Literal strings, kept as written, as a value of the wrong type.
        "include_tests = 'fk_canary0000000000.\\x41bCdEfGh12345678'\n",
        "include_tests = 'fk_canary0000000000. AbCdEfGh12345678'\n",
        "include_tests = '''fk_canary0000000000.\nAbCdEfGh12345678'''\n",
        "include_tests = '''fk_canary0000000000.\\x41bCdEfGh12345678'''\n",
        "include = 'fk_canary0000000000.\\x41bCdEfGh12345678'\n",
        "include = ['fk_canary0000000000. AbCdEfGh12345678', 1, true]\n",
        // A duplicate key whose name is the bare secret.
        "AbCdEfGh12345678 = 1\nAbCdEfGh12345678 = 2\n",
        "[rules]\nAbCdEfGh12345678 = \"off\"\nAbCdEfGh12345678 = \"off\"\n",
        "[AbCdEfGh12345678]\n[AbCdEfGh12345678]\n",
        // Rule IDs: plain, an escape after the dot, split by `\n`, `-`, `/`.
        "[rules]\n\"fk_canary0000000000.AbCdEfGh12345678\" = \"off\"\n",
        "[rules]\n\"fk_canary0000000000.\\u0041bCdEfGh12345678\" = \"off\"\n",
        "[rules]\n\"fk_canary0000000000.AbCd\\nEfGh12345678\" = \"off\"\n",
        "[rules]\n\"fk_canary0000000000.AbCd-EfGh12345678\" = \"off\"\n",
        "[rules]\n\"fk_canary0000000000.AbCd/EfGh12345678\" = \"off\"\n",
        // Patterns: the same spellings.
        "exclude = [\"fk_canary0000000000.AbCdEfGh12345678/[a\"]\n",
        "exclude = [\"fk_canary0000000000.\\u0041bCdEfGh12345678/[a\"]\n",
        "exclude = [\"fk_canary0000000000.AbCd\\nEfGh12345678/[a\"]\n",
        "include = [\"src\", \"fk_canary0000000000.AbCd-EfGh12345678/[a\"]\n",
        "include = [\"fk_canary0000000000.AbCd/EfGh12345678/{a\"]\n",
    ];
    assert!(bodies.len() >= 20);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("fk_canary0000000000.AbCdEfGh12345678");
    std::fs::create_dir(&dir).unwrap();
    for body in bodies {
        std::fs::write(dir.join("fusorlint.toml"), body).unwrap();
        let Err(e) = load_config(&dir, None) else {
            panic!("no error for {body:?}");
        };
        for text in [format!("{e}"), format!("{e:?}"), format!("{e:#?}")] {
            no_piece_of_the_secret(body, &text);
        }
    }
}
