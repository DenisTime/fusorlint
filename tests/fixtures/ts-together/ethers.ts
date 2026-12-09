import { Contract, JsonRpcProvider, WebSocketProvider, ethers } from "ethers";

const abi = ["event Transfer(address indexed from, address indexed to, uint256 value)"];
export const provider = new JsonRpcProvider(process.env.REACT_APP_FUSION_API_KEY); // expect: ts/public-env-key
export const socket = new WebSocketProvider(process.env.WSS_URL!); // expect: ts/websocket
export const fallback = new ethers.JsonRpcProvider(`https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678`); // expect: ts/key-in-url

export async function watch(address: string) {
  const token = new Contract(address, abi, provider);
  const head = await provider.getBlock("latest"); // expect: ts/filtered-read
  const slot = await provider.getStorage(address, 0);
  const logs = await provider.getLogs({ address }); // expect: ts/unlisted-action
  const past = await token.queryFilter("Transfer"); // expect: ts/unlisted-action
  token.on("Transfer", (from: string, to: string) => console.log(from, to)); // expect: ts/unlisted-action
  token.once(token.filters.Transfer(), () => {}); // expect: ts/unlisted-action
  provider.on({ address, topics: [] }, () => {}); // expect: ts/unlisted-action
  await provider.send("eth_newFilter", [{ address }]); // expect: ts/unlisted-method
  await provider.send("debug_traceTransaction", ["0x0"]); // expect: ts/unlisted-method
  await provider.send("eth_sendTransaction", [{ to: address }]); // expect: ts/node-signing
  await provider.send("eth_accounts", []); // expect: ts/node-signing
  await provider.send("eth_requestAccounts", []); // expect: ts/node-signing
  await provider.send("eth_signTypedData_v4", [address, "{}"]); // expect: ts/node-signing
  const signer = await provider.getSigner(); // expect: ts/node-signing
  return { head, slot, logs, past, signer };
}
