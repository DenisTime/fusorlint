import { EventEmitter } from "node:events";
import { createPublicClient, createTestClient, http, type Address } from "viem";
import { JsonRpcProvider } from "ethers";
import { getLogs } from "./store";

const client = createPublicClient({ transport: http(process.env.RPC_URL) });
const testClient = createTestClient({ mode: "anvil", transport: http() });
const provider = new JsonRpcProvider(process.env.RPC_URL);
const emitter = new EventEmitter();
const socket = new WebSocket("wss://example.invalid");
const cache = { getLogs: () => [] as string[] };

class LogStore {
  getLogs() {
    return [];
  }
}

const store = new LogStore();

// client.getLogs({ address }) in a comment is not a call.
export async function read(address: Address) {
  emitter.on("Transfer", () => {});
  emitter.once("Approval", () => {});
  socket.on("Message", () => {});
  process.on("SIGINT", () => process.exit(0));
  provider.on("block", () => {});
  provider.once("error", () => {});
  provider.on("network", () => {});
  provider.on("debug", () => {});
  provider.on(eventName, () => {});
  await testClient.mine({ blocks: 1 });
  await client.getBalance({ address });
  await client.getBlock();
  await provider.getSigner();
  await provider.send("eth_chainId", []);
  store.getLogs();
  cache.getLogs();
  getLogs(client, { address });
  return "client.getLogs()";
}

declare const eventName: string;
