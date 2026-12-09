import type { PublicClient } from "viem";

// No client of a known origin: the first read by name is taken.
export async function load(client: PublicClient, hash: `0x${string}`) {
  const height = await client.getBlockNumber();
  const tx = await client.getTransaction({ hash }); // flagged
  return { height, tx };
}
