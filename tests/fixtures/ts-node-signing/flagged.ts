import { createPublicClient, createWalletClient, http } from "viem";
import { mainnet } from "viem/chains";
import { ethers, JsonRpcProvider } from "ethers";

const url = process.env.RPC_URL!;
const client = createPublicClient({ chain: mainnet, transport: http(url) });

export async function raw(tx: unknown, from: string, data: string, typed: string) {
  await client.request({ method: "eth_sendTransaction", params: [tx] }); // flagged
  await client.request({ method: "eth_accounts" }); // flagged
  await client.request({ method: "eth_sign", params: [from, data] }); // flagged
  await client.request({ method: "personal_sign", params: [data, from] }); // flagged
  await client.request({ method: "eth_signTypedData_v4", params: [from, typed] }); // flagged
  await client.request({ method: "eth_signTransaction", params: [tx] }); // flagged
  await client.request({ method: "eth_requestAccounts" }); // flagged
  await client.request({ method: "wallet_switchEthereumChain", params: [{ chainId: "0x1" }] }); // flagged
  await client.request({ method: `eth_sendTransaction`, params: [tx] }); // flagged
}

export const wallet = createWalletClient({
  account: "0x5FbDB2315678afecb367f032d93F642f64180aa3", // flagged
  chain: mainnet,
  transport: http(url),
});

export const templated = createWalletClient({
  account: `0x${process.env.SENDER_ADDRESS}`, // flagged
  transport: http(url),
});

const transport = http(url);
export const throughName = createWalletClient({
  account: "0x5FbDB2315678afecb367f032d93F642f64180aa3" as `0x${string}`, // flagged
  transport,
});

const provider = new JsonRpcProvider(url);
export const signer = await provider.getSigner(); // flagged
export const direct = await new JsonRpcProvider(url).getSigner(); // flagged
const from = "0x0";
const data = "0x";
export const indexed = new ethers.JsonRpcProvider(url).getSigner(0); // flagged
await provider.send("eth_accounts", []); // flagged
await provider.send(`eth_sign`, [from, data]); // flagged
await provider.send("eth_sendTransaction", [{ to: "0x0", value: "0x1" }]); // flagged

// A URL written out that is not a node on this machine, and a local URL held in a variable.
const remote = new JsonRpcProvider("https://rpc.example/rpc");
await remote.send("eth_accounts", []); // flagged
const localUrl = "http://127.0.0.1:8545";
await new JsonRpcProvider(localUrl).getSigner(); // flagged
export const remoteWallet = createWalletClient({
  account: "0x5FbDB2315678afecb367f032d93F642f64180aa3", // flagged
  transport: http("https://rpc.example/rpc"),
});
