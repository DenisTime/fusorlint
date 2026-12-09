import { createPublicClient, http } from "viem";

export const client = createPublicClient({ transport: http() });
export const block = await client.getBlock();
