import { createPublicClient, http } from "viem";

// Reads that the documentation lists as served in full, and look-alike names.
const client = createPublicClient({ transport: http(process.env.RPC_URL) });
export const height = await client.getBlockNumber();
export const balance = await client.getBalance({ address: "0x0" });
export const count = await client.getTransactionCount({ address: "0x0" });

// A function of this file called getBlock.
function getBlock(n: number) {
  return { n };
}
getBlock(1);
