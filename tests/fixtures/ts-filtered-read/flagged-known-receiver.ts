import { createPublicClient, http } from "viem";
import { db } from "./db";

// The first read by name is on a database object; the finding goes to the
// first read on a client built in this file.
const client = createPublicClient({ transport: http(process.env.RPC_URL) });
export const row = await db.getTransaction("id");
export const block = await client.getBlock(); // flagged
