import { createPublicClient } from "viem";

// A viem file that calls a webSocket it neither imports nor declares.
export const client = createPublicClient({ transport: webSocket(process.env.WSS_URL) });
