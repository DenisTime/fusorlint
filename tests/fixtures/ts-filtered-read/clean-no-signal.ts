// No viem or ethers import: a database client with methods of the same names.
import { db } from "./db";

export async function load(id: string) {
  const tx = await db.getTransaction(id);
  const block = await db.getBlock(id);
  return { tx, block };
}
