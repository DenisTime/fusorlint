import { createPublicClient, createWalletClient, custom, http } from "viem";
import { JsonRpcProvider } from "ethers";

declare const window: { ethereum: { request(args: object): Promise<unknown> } };
declare const res: { send(body: string): void };
declare const ethereum: { request(args: object): Promise<unknown> };

const client = createPublicClient({ transport: http(process.env.RPC_URL) });
const wallet = createWalletClient({ transport: custom(window.ethereum) });
const provider = new JsonRpcProvider(process.env.RPC_URL);
const method = "eth_getLogs";

export async function raw(name: string) {
  await client.request({ method: "eth_chainId" });
  await provider.send("eth_blockNumber", []);
  await client.request({ method });
  await client.request({ method: method });
  await provider.send(method, []);
  await client.request({ method: `eth_${name}` });
  await client.request({ method: "anvil_mine", params: [1] });
  await provider.send("hardhat_reset", []);
  await provider.send("evm_snapshot", []);
  await wallet.request({ method: "wallet_switchEthereumChain", params: [{ chainId: "0x1" }] });
  await ethereum.request({ method: "eth_requestAccounts" });
  await fetchJson({ method: "POST", url: "/api" });
  res.send("not_found");
  await client.request({ methodName: "eth_getLogs" });
  const doc = "eth_getLogs is the method behind getLogs";
  return doc;
}

declare function fetchJson(args: object): Promise<unknown>;
