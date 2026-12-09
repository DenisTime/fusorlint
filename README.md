# fusorlint

Unofficial porting linter for projects that move to Quant Fusion.

`fusorlint` reads the TypeScript, JavaScript, Solidity and configuration files of a project and reports where the code relies on something that Quant's documentation for the Fusion rollup does not list: a JSON-RPC method, an override, signing by the node, a helper contract. It also reports a key written where others can read it. Each finding says where it is, why it was reported, what to do instead, and what it rests on: a page of [Quant's documentation](https://docs.overledger.dev), as read on 2026-11-30, or an assumption of this tool.

It works offline. It reads files and prints; it sends nothing anywhere and runs none of the project's code.

> **Unofficial.** This is an independent, community-maintained project. It is not affiliated with, endorsed by, sponsored by or supported by Quant Network Limited or its affiliates. It does not provide access to Quant's services; to use them you need your own Quant Connect account and API key, and your use of them is governed by your own agreement with Quant. Provided as is, without warranty.

## What a finding means

- **error**: Quant's documentation does not list what the code relies on, such as a method, an override or signing by the node; or a key is written where others can read it.
- **warning**: the code may rely on something the documentation does not list, or the rule rests on an assumption of this tool; check it.
- **info**: design advice or a fact worth knowing; it never fails a run.

The rule table says which rules rest on an assumption of this tool. A rule that rests on an assumption, and every Solidity rule, never reports an error.

When the tool cannot tell what an object is, it warns; it reports an error about a library call only on a client it has identified. The three rules about calls on a receiver (`ts/unlisted-action`, `ts/unlisted-method`, `ts/override`) report an error on a client that the file shows was built or typed by a library, or for a library function called by its own name, and a warning on any other receiver, such as a parameter without a type, a value typed `any`, a loop variable, a global, or a name imported through a project path alias like `@/lib/client`. The message of such a warning says the tool could not tell what the receiver is.

A clean run proves nothing about how a project behaves on the rollup. It means only that the tool found none of the patterns it looks for in the files it could read. The tool knows what its data files hold from Quant's documentation and nothing more; where the documentation has changed since it was read, a finding may be out of date.

## Install

From a checkout of this repository, with Rust 1.91 or later:

```sh
cargo install --locked --path crates/fusorlint
```

This puts `fusorlint` in Cargo's `bin` folder, `~/.cargo/bin` by default. When a release is tagged, its page on GitHub carries archives of the binary for Linux (x86-64), macOS (Apple silicon and Intel) and Windows (x86-64), with a file of their SHA-256 sums. The Linux archive is built on Ubuntu 22.04 and needs glibc 2.35 or newer. The macOS binaries are not signed.

## A run on the sample project

`tests/fixtures/sample-project` is a small project to try the tool on: a Foundry folder with three contracts, five scripts in `scripts/` (four with viem, one of which is unfinished, and one with ethers), two files of a web app in `app/`, and a `test/` folder. From the root of this repository:

```sh
fusorlint tests/fixtures/sample-project
```

The run exits with code 1, because it finds errors, and prints:

<!-- gen:sample-run:start -->

```text
tests/fixtures/sample-project/foundry.toml:7:1 info cfg/evm-version
  evm_version is set to cancun, newer than paris. Quant's documentation does not say which EVM version Fusion supports, so this rule rests on an assumption of this tool: that bytecode built for a newer version may use opcodes the target lacks.
  instead: Check the version against what the documentation lists, or build for paris.
  source: an assumption of this tool

tests/fixtures/sample-project/foundry.toml:13:1 info cfg/fork
  eth_rpc_url is set in this profile, so forge test and forge script run against a fork of that endpoint, pinned to fork_block_number or to the latest block. A fork needs the node to return the code, balance and storage of every account it touches, yours or not, and Quant's documentation does not list such reads in full: it lists reads of other accounts' state as filtered by account, so, by the documentation, a fork may not see every account it reads.
  instead: Test against data you own, or check each fork read against the documentation.
  source: Quant's documentation, page "Fusion Rollup"

tests/fixtures/sample-project/foundry.toml:22:35 error cfg/key-in-config
  This configuration file holds a key-shaped text (fk_canary0000000000.…); if it is a key, its secret travels with the repository to everyone who can read it.
  instead: Revoke this key, then put its replacement in an environment variable and name the variable in foundry.toml, for example "${FUSION_RPC_URL}", so that the file holds the name and never the key. If it is not a key, put # fusorlint-disable-next-line cfg/key-in-config on the line before it.
  source: Quant's documentation, page "Authentication"

tests/fixtures/sample-project/scripts/client.ts:5:19 info ts/plain-http-transport
  viem's http transport takes its URL from FUSION_RPC_URL, a variable whose name says it holds the endpoint; if the key is in that URL, viem prints that URL in its error messages.
  instead: Keep the key out of the URL and send it in the X-API-Key header, as Quant's documentation prefers for servers.
  source: Quant's documentation, page "Authentication"

tests/fixtures/sample-project/scripts/client.ts:6:12 warning ts/multicall
  `batch: { multicall }` makes viem group reads into calls to a helper contract. This finding rests on an assumption of this tool, not on a page of Quant's documentation: a multicall goes through a helper contract, and the tool does not assume that contract is deployed on the target.
  instead: Send the reads one by one, or check the helper contract is deployed. viem can also run the batch without the helper contract, with `deployless: true`.
  source: an assumption of this tool

tests/fixtures/sample-project/scripts/client.ts:11:46 warning ts/public-env-key
  NEXT_PUBLIC_FUSION_API_KEY reaches viem's http transport; with the prefix NEXT_PUBLIC_, its value is copied into the code that every visitor downloads.
  instead: Keep the key on a server: read it there from a variable without a public prefix, and let the browser call your server instead of the endpoint.
  source: Quant's documentation, page "Authentication"

tests/fixtures/sample-project/scripts/client.ts:15:53 warning ts/websocket
  A viem `webSocket()` transport is used. This rests on an assumption of this tool: Quant's documentation gives an HTTPS address and names subscriptions as a rejected category, but it does not mention a WebSocket address.
  instead: Use an HTTP transport and poll.
  source: an assumption of this tool

tests/fixtures/sample-project/scripts/events.ts:21:29 error ts/unlisted-action
  getLogs needs eth_getLogs, which is not among the methods that Quant's documentation lists as served.
  instead: Read events from the receipts of your own transactions.
  source: Quant's documentation, page "Fusion Rollup"

tests/fixtures/sample-project/scripts/register.ts:21:12 error ts/node-signing
  This wallet client has an address as its account and an HTTP transport, so viem asks the node to sign (eth_sendTransaction, eth_signTypedData_v4, personal_sign); these are not among the methods that Quant's documentation lists as served.
  instead: Give the client a local account, for example privateKeyToAccount(process.env.PRIVATE_KEY), so that viem signs in your code and sends the raw transaction.
  source: Quant's documentation, page "Fusion Rollup"

tests/fixtures/sample-project/scripts/register.ts:33:5 warning ts/override
  stateOverride is passed to simulateContract, and Quant's documentation says that eth_call accepts no state override; this tool could not tell what the receiver of the call is.
  instead: Leave the override out: deploy the state you need, or run this check against a local node.
  source: Quant's documentation, page "Fusion Rollup"

tests/fixtures/sample-project/scripts/report.ts:9:63 error ts/key-in-url
  This URL holds a key-shaped text (fk_canary0000000000.…) in its path; if it is a key, its secret travels with the code to everyone who can read it.
  instead: Revoke this key, then read its replacement from an environment variable on a server and send it in the X-API-Key header, as Quant's documentation describes. If it is not a key, put // fusorlint-disable-next-line ts/key-in-url on the line before it.
  source: Quant's documentation, page "Authentication"

tests/fixtures/sample-project/scripts/report.ts:14:32 error ts/unlisted-action
  queryFilter needs eth_getLogs, which is not among the methods that Quant's documentation lists as served.
  instead: Read events from the receipts of your own transactions.
  source: Quant's documentation, page "Fusion Rollup"

tests/fixtures/sample-project/scripts/report.ts:16:37 error ts/unlisted-method
  debug_traceTransaction is not among the methods that Quant's documentation lists as served.
  instead: The method is not among those the documentation lists, and this tool's data has no replacement for it.
  source: Quant's documentation, page "Fusion Rollup"

tests/fixtures/sample-project/scripts/watch.ts:11:1 warning parse-error
  The file could not be parsed (Unexpected token), so no other rule ran on it.
  instead: Fix the syntax, or exclude the file in fusorlint.toml if it is not meant to be scanned.
  source: an assumption of this tool

tests/fixtures/sample-project/src/Batcher.sol:22:58 warning sol/well-known-address
  0xcA11bde05977b3631167028862bE2a173976CA11 is the address of Multicall3, a helper contract deployed at the same address on many chains; this tool does not assume it is deployed on Fusion.
  instead: Check that the contract exists on the target before relying on it, or deploy your own and take its address from configuration.
  source: an assumption of this tool

tests/fixtures/sample-project/src/Registry.sol:22:9 info sol/event-without-view
  Registry emits Noted, but none of its data is kept in storage here and no public variable or view function of Registry is named after it; a client that cannot query logs may have no way to read this data back.
  instead: Keep the data in storage as well and expose it through a view function or a public variable.
  source: an assumption of this tool

6 errors, 6 warnings, 4 info in 11 files
```

<!-- gen:sample-run:end -->

The sample also holds lines that look like findings and give none: a local node in `foundry.toml`, a fork silenced by a comment, a client with its URL written out and multicall switched off, a local account that signs in the process, a browser wallet that signs the transaction it sends, a read without an override, a `getLogs` method of the script's own, a file without a library import that calls a `getLogs` of its own, a view function, a listed method and a block listener called through ethers, a method name in a plain string, Multicall3's address in a comment, and events whose data is kept in storage. `--include-tests` adds the two findings in `test/`. The repository's tests pin every finding, and check that the block above is the tool's own output.

## Command line

```text
fusorlint [OPTIONS] [PATH]...    scan files and folders (default: the current folder)
fusorlint rules                  list every rule with its severity and source
fusorlint explain <ID>           print the long text of one rule
```

| Option | What it does |
| --- | --- |
| `--format text\|json\|sarif` | The output format. Default: `text`. |
| `--max-severity-ok info\|warning` | The highest severity that still exits 0. Default: `warning`. |
| `--rule ID` | Switch a rule on, at its default severity. Repeatable. A rule that `fusorlint.toml` sets to a severity keeps that severity. |
| `--no-rule ID` | Switch a rule off. Repeatable. Wins over `--rule` and over `fusorlint.toml`. |
| `--config FILE` | The configuration file. Default: `fusorlint.toml` in the first PATH, or in its folder when it is a file. |
| `--include-tests` | Also scan test code. |
| `-h`, `--help` | Print the help. |
| `-V`, `--version` | Print the version. |

The `fusorlint.toml` of the first PATH applies to all of them. Paths that overlap are scanned once: a file reached through two of them is reported under the first. Options given before `rules` or `explain` are accepted and have no effect on them. A folder named like a subcommand, such as `rules`, `explain` or `help`, must be written with `./`, for example `fusorlint ./rules`.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | No finding above the allowed severity. With the default `--max-severity-ok warning`, warnings and info alone exit 0. |
| 1 | At least one finding above the allowed severity. |
| 2 | The tool could not run: bad arguments, an unknown rule ID, a configuration file that cannot be read, is not valid, or is not a regular file of at most 1 MiB, a path that does not exist, a folder given on the command line that cannot be listed or whose `.gitignore` or `.ignore` is not a regular file of at most 1 MiB, paths under which there is no file to scan, or a scanning process that could not be started. It prints no findings then, and says why on standard error. |

### What is scanned

- Files ending in `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs` and `.sol`, files named `foundry.toml`, and `hardhat.config.*` with one of the script extensions.
- The `.gitignore` and `.ignore` files inside the given paths are honoured, also outside a git repository. Only those count: not the ignore files of the folders above a given path, not `.git/info/exclude`, not a global git ignore file. A folder whose `.gitignore` or `.ignore` is not a regular file of at most 1 MiB is not entered and gets one `parse-error` warning. An ignore file that is a link is not read, and its folder is not scanned. Hidden files and folders are skipped.
- Links met below a given path are not followed: a linked file or folder is skipped, so a link never leads the scan out of the given paths.
- `node_modules`, `out`, `cache`, `artifacts` and `dist` are skipped at any depth, and `lib` where its parent folder holds a `foundry.toml`.
- Test code is skipped unless `--include-tests` is given or `include_tests = true` is set: folders named `test`, `tests` and `__tests__` below a given path, and files named `*.test.*`, `*.spec.*` or `*.t.sol`. A file given on the command line is scanned even when it is test code, and a folder named `test`, `tests` or `__tests__` given on the command line is scanned whole, its test files included. A folder that only lies inside a test folder is scanned with its own test code skipped.
- A file gives at most 100 findings of each rule, the first by position; when a rule has more, one more finding of that rule, at the file's first line, says how many were left out.

**How a file is read.** The files are scanned in a separate process, which the tool starts from its own executable. A file that crashes the parsers, or that takes longer than 20 seconds, gets one `parse-error` warning; a new process takes the next file, and the run goes on. Before a file is parsed there are two checks only: a file larger than 4 MiB, or one whose brackets nest deeper than 2,000 levels, gets a `parse-error` warning instead. The same holds for a file with a syntax error, a folder that cannot be listed and a file whose name is not UTF-8. If the scanning process cannot be started at all, for example where the system forbids a program to start another, or the executable was removed or replaced by another version during the run, the run stops with exit code 2.

### Output

**text** (the default): one block for each finding, in path order. Its first line is `path:line:column severity rule`; then come the message, what to do `instead`, and the source. A line of counts ends the output: the findings by severity and the files scanned, such as `7 errors, 5 warnings, 4 info in 12 files`, or `no findings in 12 files`. When there is no file to scan under the given paths, the tool prints nothing on standard output in any format, says `no file to scan under the given paths` on standard error and exits with code 2, since a lint that looked at nothing must not pass. There is colour only when standard output is a terminal, and never with `NO_COLOR` set. Control characters, format characters (such as bidirectional controls and zero-width characters) and the line and paragraph separators in a path or a message are shown as `\u{..}` escapes.

**json**: an array of findings, in the same order. Each finding has these fields:

| Field | Value |
| --- | --- |
| `rule` | The rule ID. |
| `severity` | `"error"`, `"warning"` or `"info"`: the finding's own, after configuration. A call on a receiver the tool cannot place is a warning where the same call on a client is an error. |
| `path` | The file: the path given on the command line followed by the file's place below it, with `/` between the parts and no leading `./`. |
| `start` | `{ "line": 1, "column": 1 }`: where the finding starts. Both count from 1; the column counts characters, not bytes. |
| `end` | The same, for where it ends. The end column is the one after the last character. |
| `message` | Why the finding was reported. |
| `instead` | What to do instead. |
| `source` | `{ "docs": "<page title>" }` for a page of Quant's documentation, or `"assumption"`. |

**sarif**: SARIF 2.1.0, with the rule table as the tool's rules and one result for each finding. Columns count Unicode code points. For GitHub code scanning, run it from the repository root with a relative path, `fusorlint --format sarif .`, so that the file locations are relative to the repository; an absolute path gives `file://` locations.

**Keys.** No output shows a key's secret. A key-shaped text in a message, a path or an error message appears as `fk_<keyId>.…`: the key ID, then an ellipsis, also when control or format characters are written inside the key.

## Configuration

The tool reads `fusorlint.toml` in the first PATH, or the file that `--config` names. It holds four settings, all optional:

```toml
# Scan only these paths. A folder name covers everything in it.
include = ["scripts", "src"]
# Leave these out, for example the part of a project that talks to another chain.
exclude = ["scripts/mainnet/**"]
# Scan test code too, as --include-tests does.
include_tests = false

[rules]
"ts/multicall" = "off"
"ts/filtered-read" = "info"
"cfg/fork" = "warning"
```

- `include` and `exclude` take glob patterns, matched against a file's path below the given path, with `/` between the parts.
- `[rules]` takes a rule ID and one of `off`, `info`, `warning` or `error`. A rule set to a severity is on, `ts/filtered-read` too. A rule that rests on an assumption, and every Solidity rule, is never reported above `warning`, whatever is set here; nor is a call on a receiver the tool cannot place.
- An unknown setting, an unknown rule ID, a severity that is not one of the four, or a pattern that is not valid stops the run with exit code 2. The message gives the place in the file, never the text there.
- The tool assumes that everything it scans is meant for the Fusion rollup. Leave out the parts of a project that are meant for other chains with `exclude`.

## Silencing a finding

A comment `fusorlint-disable-next-line`, followed by rule IDs, silences those rules on the next line. Without an ID it silences every rule on that line.

```ts
// fusorlint-disable-next-line ts/unlisted-action
const logs = await archive.getLogs({ address });
```

```toml
# fusorlint-disable-next-line cfg/fork
eth_rpc_url = "https://rpc.example/mainnet"
```

- In scripts and in Solidity the marker follows `//`, or `/*` or `/**` on the first line of a block comment: a marker on a later line of a block comment is not read. In `foundry.toml` it follows `#`.
- The marker must start the comment. IDs are separated by spaces or commas. Words that are not rule IDs are ignored; a comment that names no rule ID but holds other words silences nothing.
- A disable comment never silences `parse-error`, with or without rule IDs: a file that could not be read must not pass unseen. `parse-error` is switched off only in `[rules]` or with `--no-rule parse-error`.
- To switch a rule off everywhere, set it to `"off"` in `[rules]`, or pass `--no-rule ID`.

## Rules

`docs: <page>` names the page of Quant's documentation that a rule rests on, by its title. `assumption` marks a rule that rests on an assumption of this tool. `fusorlint rules` prints the same list, and `fusorlint explain <ID>` the long text of one rule.

<!-- gen:rules:start -->

| Rule | Severity | Source | What it reports |
| --- | --- | --- | --- |
| `cfg/evm-version` | info | assumption | The configured EVM version is newer than paris. |
| `cfg/fork` | info | docs: Fusion Rollup | The configuration forks a network. |
| `cfg/key-in-config` | error | docs: Authentication | A key-shaped string is written in a configuration file. |
| `parse-error` | warning | assumption | A file could not be parsed. |
| `sol/event-without-view` | info | assumption | An event carries data that no view function could return. |
| `sol/well-known-address` | warning | assumption | The code uses the address of a well-known helper contract. |
| `ts/filtered-read` | info, off by default | docs: Fusion Rollup | A read that Quant's documentation lists as partly filtered. |
| `ts/key-in-url` | error | docs: Authentication | A key-shaped text is written inside a URL or string literal. |
| `ts/multicall` | warning | assumption | Multicall batching is used. |
| `ts/node-signing` | error | docs: Fusion Rollup | Signing is asked of the node. |
| `ts/override` | error; warning when the receiver cannot be placed | docs: Fusion Rollup | A state or block override is passed to a call. |
| `ts/plain-http-transport` | info | docs: Authentication | The URL that holds the key is passed straight to the transport. |
| `ts/public-env-key` | warning | docs: Authentication | A key is read from a variable that is shipped to the browser. |
| `ts/unlisted-action` | error; warning when the receiver cannot be placed | docs: Fusion Rollup | A library call needs a method that Quant's documentation does not list. |
| `ts/unlisted-method` | error; warning when the receiver cannot be placed | docs: Fusion Rollup | A raw request names a method that Quant's documentation does not list. |
| `ts/websocket` | warning | assumption | A WebSocket transport is used. |

<!-- gen:rules:end -->

**How a library call is recognised.** The rules about calls read the syntax tree, not the text. They fire only when the file imports viem (`viem`, `viem/*`), ethers (`ethers`, `@ethersproject/*`) or Hardhat's `ethers` or `viem`, directly or in a file it imports by a relative path one step away; an import from wagmi (`wagmi`, `wagmi/*`, `@wagmi/core`) counts as well. A name alone is never enough. The receiver of a call is judged to be a client of a library, something else, or unknown. A call on a client is reported as an error. A call on something else is not reported. A call on an unknown receiver is reported as a warning, and only when the file does not define a method of that name itself. Wallets in a browser (`custom(window.ethereum)`, `BrowserProvider`, `Web3Provider`) are left alone, and so, for `ts/node-signing`, is a client whose URL is written out as a node on this machine, such as `http://127.0.0.1:8545`. Methods with the prefixes `anvil_`, `hardhat_` and `evm_` are never reported. `http`, `webSocket`, `fallback`, `createConfig` and `createClient` taken from wagmi or `@wagmi/core` count as viem's own for the rules about transports, keys, WebSocket and multicall.

## What it does not do

- **No types.** It does no type checking and resolves no types across files. A call hidden behind a wrapper of the project's own is not found.
- **One step of imports.** A file's library imports are followed through relative imports one step away, and only inside the paths given. Scanning a subfolder can lose the import of a file that imports from outside it. Imports through a path alias, such as `@/lib/client`, are not read.
- **Receivers it cannot place.** For a receiver reached through more than 128 chained calls whose start the tool cannot place, or a name with more than about 250 different bindings, the tool gives up on the receiver and reports nothing for the call.
- **Names bound again.** A library's name that the file binds again, such as an `http` imported from viem and declared again as a parameter or a variable in the same file, stops counting as the library's anywhere in that file.
- **Method names written out only.** A method name held in a variable, or built in a template with an expression, is not read.
- **wagmi's own calls.** wagmi's hooks and the actions of `@wagmi/core` are not in the data: a call to one of them gives no finding.
- **Newer Solidity syntax.** Solidity syntax newer than the parser knows, such as transient storage or a `layout at` clause, gives a `parse-error` warning, and no other rule runs on that file.
- **Keys with a digit.** `ts/key-in-url` and `cfg/key-in-config` report a key-shaped text only when its secret part holds a digit, so that most column names and placeholders stay silent. This is an assumption of this tool, and a real secret without a digit is missed. A text of that shape that is not a key, such as a dotted column name with a digit, is silenced with a disable comment.
- **Forks set in files.** `cfg/fork` reports `eth_rpc_url` in a profile of `foundry.toml`, unless it names a local node, and `forking` in a Hardhat network. Foundry has no `fork_url` setting, and a `--fork-url` given to Foundry on the command line is not seen.
- **No rewriting** of code.
- **No editor plugin**, and no ESLint or solhint plugin.
- **No web3.js rules**: viem and ethers only.
- **No Vyper.**
- **No check against the rollup.** It sends nothing anywhere, so it cannot tell what a gateway answers. It knows only what its data files say that Quant's documentation lists.
- **One target.** It assumes that everything it scans is meant for the Fusion rollup. There is no scoping by client: leave out the code for other chains with `exclude`.

## Sources and assumptions

Every rule names its source: a page of Quant's documentation, by its title, or an assumption of this tool. The facts the rules rest on are kept as JSON in `crates/fusorlint-core/data/` and compiled into the binary. Four of the files are copied unchanged from the data of another project; each of their facts names its source and the date it was read: a page of Quant's documentation, or, for the characters of a key, an assumption.

| File | What it holds | Source |
| --- | --- | --- |
| `rpcMethods.json` | The 23 JSON-RPC methods that the documentation lists as served, each with its tier | Fusion Rollup, read 2026-11-30 |
| `unservedMethods.json` | Methods and method prefixes outside that list, by the category the documentation names | Fusion Rollup, read 2026-11-30 |
| `viemActions.json` | For each viem action, the methods it calls and whether the documentation lists them | The source code of viem 2.58.8, and Fusion Rollup, read 2026-11-30 |
| `gateway.json` | The form of a key, the RPC route, the rate limit and the health check | Authentication and Liveness check, read 2026-11-30; the characters of a key are an assumption |
| `ethersCalls.json` | The ethers calls that need a method outside the list | assumption |
| `wellKnownAddresses.json` | Helper contracts found at the same address on many chains | assumption |

`SOURCES.md` in the same folder says how to refresh the copied files. A change to a data file names the page of Quant's documentation it rests on, or marks the entry as an assumption. A viem action that the data marks as `unknown` gives no finding.

### Assumptions of this tool

- `cfg/evm-version`: the documentation does not say which EVM version Fusion supports. The tool assumes that bytecode built for a version newer than paris may use opcodes the target lacks.
- `ts/multicall` and `sol/well-known-address`: the tool does not assume that helper contracts such as Multicall3, Permit2, the deterministic deployment proxy or the ERC-4337 entry points are deployed.
- `ts/websocket`: the documentation gives an HTTPS address and lists subscriptions among the rejected categories; it does not mention a WebSocket address.
- `sol/event-without-view`: log queries are not among the methods that the documentation lists, so a client may have no way to read an event back. The rule is a heuristic that looks at what the emitting function keeps in storage.
- `parse-error`: the tool could not read a file. It says nothing about the project.
- A key-shaped text is `fk_`, an ID, a dot and a secret, the ID and the secret each of at least eight letters, digits, `_` or `-`. The two key rules report it only when its secret holds a digit.
- Which ethers call needs which method, and which method belongs to which category that the documentation names, is this tool's reading.
- Everything scanned is meant for the Fusion rollup.

## Licence

MIT or Apache-2.0, at your option: see `LICENSE-MIT` and `LICENSE-APACHE`.

The licence covers this project's own code and text. It grants and claims no right in Quant's services, documentation, names or trade marks. Quant, Overledger and the names of Quant's products are names, and may be trade marks, of Quant Network Limited or its affiliates. They appear here only to name the platform this tool's rules are about and the documentation they rest on.
