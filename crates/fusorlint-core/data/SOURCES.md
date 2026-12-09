# Sources of the data files

Dated 2026-12-08.

| File | Origin |
| --- | --- |
| `rpcMethods.json` | Copied unchanged from the fusorkit package's `data/` folder. The 23 methods the documentation lists as served. |
| `unservedMethods.json` | Copied unchanged from the same folder. Methods and method prefixes the documentation lists as rejected, by category. |
| `viemActions.json` | Copied unchanged from the same folder. For each viem action, the RPC methods it calls and whether the documentation lists them. |
| `gateway.json` | Copied unchanged from the same folder. The form of the API key and the rate limits. |
| `ethersCalls.json` | Written for this linter. Ethers calls that need methods outside the methods the documentation lists. Source: `assumption`. |
| `wellKnownAddresses.json` | Written for this linter. Contracts usually deployed at the same address on other chains. Source: `assumption`. |

The page title of a fact is the part of its evidence source after
`Quant documentation (docs.overledger.dev): `.

## Refreshing

Copy the four fusorkit files over the ones here without editing them, run
`cargo test --workspace`, and update the date above. The two files marked
`assumption` are edited by hand here.
