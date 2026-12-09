import { createPublicClient, http } from "viem";

export const client = createPublicClient({ transport: http(process.env.RPC_URL) });
