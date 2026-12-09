import { createPublicClient, http } from "viem";

// A viem file that calls a multicall it neither imports nor declares.
const client = createPublicClient({ transport: http(process.env.RPC_URL) });
await multicall(client, { contracts: [] });
