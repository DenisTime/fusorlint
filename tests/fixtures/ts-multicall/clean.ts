import { createPublicClient, getContract, http, parseAbi, type PublicClient } from "viem";
import { multicall as viemMulticall } from "viem/actions";
import { JsonRpcProvider } from "ethers";

const url = process.env.RPC_URL!;
const abi = parseAbi(["function multicall(bytes[] data) returns (bytes[])"]);

// Batching switched off, or by a value the tool cannot read.
export const off = createPublicClient({ transport: http(url), batch: { multicall: false } });
export const unsure = createPublicClient({ transport: http(url), batch: { multicall: enabled } });

// JSON-RPC batching of the transport is not multicall.
export const rpcBatch = createPublicClient({ transport: http(url, { batch: true }) });
export const rpcSized = createPublicClient({ transport: http(url, { batch: { batchSize: 10 } }) });

// A contract that has a function called multicall (a swap router).
const router = getContract({ address: "0x0", abi, client: rpcBatch });
await router.write.multicall([["0x"]]);

// A function of this file that happens to be called multicall.
function multicall(items: string[]) {
  return items.join(",");
}
multicall(["a", "b"]);

// An object of this file with a multicall method, given no viem shape.
const queue = { multicall: (xs: string[]) => xs.length };
queue.multicall(["a"]);

// Deployless multicall needs no helper contract.
export const deployless = createPublicClient({
  transport: http(url),
  batch: { multicall: { deployless: true } },
});
await off.multicall({ contracts: [], deployless: true });
await viemMulticall(off, { contracts: [], deployless: true });

// A client received from elsewhere: its origin is not known.
export async function received(other: PublicClient) {
  return other.multicall({ contracts: [], allowFailure: false });
}

// A class of this file with a multicall method.
class Batcher {
  multicall(calls: { contracts: string[] }) {
    return calls.contracts.length;
  }
  run() {
    return this.multicall({ contracts: [] });
  }
}
new Batcher().run();

// An object of this file, given a viem-shaped argument.
const sdk = { multicall: (o: { contracts: string[] }) => o.contracts.length };
sdk.multicall({ contracts: [] });

// An ethers provider wrapped by a multicall package of its own.
const provider = new JsonRpcProvider(url);
await provider.multicall(calls);
await provider.multicall([["0x0", "0x"]]);
