import { Contract, JsonRpcProvider } from "ethers";

const abi = [
  "event Noted(bytes32 indexed name, string note)",
  "function ownerOf(bytes32 name) view returns (address)",
];

// Written here while trying things out.
const provider = new JsonRpcProvider("https://rpc.example/rpc/fk_canary0000000000.AbCdEfGh12345678");

export async function report(registry: string, name: string, hash: string) {
  const contract = new Contract(registry, abi, provider);
  const owner = await contract.ownerOf(name);
  const notes = await contract.queryFilter(contract.filters.Noted(name));
  const chainId = await provider.send("eth_chainId", []);
  const trace = await provider.send("debug_traceTransaction", [hash]);
  provider.on("block", (block: number) => console.log(`block ${block}`));
  // The method behind queryFilter, named in the report.
  const via = "eth_getLogs";
  return { owner, notes, via, chainId, trace };
}
