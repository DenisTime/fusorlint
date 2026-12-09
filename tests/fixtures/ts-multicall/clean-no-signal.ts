import { createPublicClient, http } from "./my-client";

// No viem or ethers import here or one relative import away: names alone say nothing.
const client = createPublicClient({ transport: http(url), batch: { multicall: true } });
await client.multicall({ contracts: [] });
await multicall(client, { contracts: [] });
