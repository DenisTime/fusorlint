import { createPublicClient, http } from "viem";

export const client = createPublicClient({ transport: http(), batch: { multicall: true } });
