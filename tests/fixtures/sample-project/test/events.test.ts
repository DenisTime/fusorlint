import { createPublicClient, createTestClient, http, parseAbiItem, type Address } from "viem";

const transport = http("http://localhost:8545");
const node = createTestClient({ mode: "anvil", transport });
const client = createPublicClient({ transport });
const noted = parseAbiItem("event Noted(bytes32 indexed name, string note)");

export async function notesAfterOneBlock(registry: Address) {
  await node.request({ method: "anvil_mine", params: ["0x1"] });
  return client.getLogs({ address: registry, event: noted });
}
