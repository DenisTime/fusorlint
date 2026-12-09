import { createPublicClient, createWalletClient, http, webSocket, parseAbi, type Address } from "viem";
import { getLogs, multicall, simulateContract } from "viem/actions";

const abi = parseAbi(["function balanceOf(address) view returns (uint256)"]);
const backup = "https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678"; // expect: ts/key-in-url

export const client = createPublicClient({
  transport: http(process.env.NEXT_PUBLIC_FUSION_API_KEY), // expect: ts/public-env-key
  batch: { multicall: true }, // expect: ts/multicall
});
export const live = createPublicClient({ transport: webSocket(process.env.WSS_URL) }); // expect: ts/websocket
export const wallet = createWalletClient({
  account: "0x5FbDB2315678afecb367f032d93F642f64180aa3", // expect: ts/node-signing
  transport: http(process.env.FUSION_RPC_URL), // expect: ts/plain-http-transport
});

export async function report(address: Address, tx: unknown, typed: string) {
  const block = await client.getBlock({ blockTag: "latest" }); // expect: ts/filtered-read
  const logs = await client.getLogs({ address }); // expect: ts/unlisted-action
  const same = await getLogs(client, { address }); // expect: ts/unlisted-action
  const filter = await client.createEventFilter({ address }); // expect: ts/unlisted-action
  client.watchEvent({ address, onLogs: () => {} }); // expect: ts/unlisted-action
  await client.request({ method: "eth_getLogs", params: [{}] }); // expect: ts/unlisted-method
  await client.request({ method: "eth_newFilter", params: [{}] }); // expect: ts/unlisted-method
  await client.request({ method: "eth_sendTransaction", params: [tx] }); // expect: ts/node-signing
  await client.request({ method: "eth_signTypedData_v4", params: [address, typed] }); // expect: ts/node-signing
  await client.request({ method: "eth_signTransaction", params: [tx] }); // expect: ts/node-signing
  await client.request({ method: "personal_sign", params: [typed, address] }); // expect: ts/node-signing
  await client.request({ method: "eth_accounts" }); // expect: ts/node-signing
  await client.request({ method: "wallet_addEthereumChain", params: [] }); // expect: ts/node-signing
  await wallet.request({ method: "eth_sign", params: [address, typed] }); // expect: ts/node-signing
  await client.call({ to: address, stateOverride: [{ address, balance: 1n }] }); // expect: ts/override
  await simulateContract(client, { address, abi, functionName: "balanceOf", blockOverrides: {} }); // expect: ts/override
  const balances = await client.multicall({ contracts: [{ address, abi, functionName: "balanceOf", args: [address] }] }); // expect: ts/multicall
  const again = await multicall(client, { contracts: [] }); // expect: ts/multicall
  const code = await client.getCode({ address });
  return { block, logs, same, filter, balances, again, code, backup };
}
