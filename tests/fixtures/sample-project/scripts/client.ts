import { createPublicClient, http, webSocket } from "viem";

// The client the scripts share. FUSION_RPC_URL holds the gateway's address, key included.
export const client = createPublicClient({
  transport: http(process.env.FUSION_RPC_URL),
  batch: { multicall: true },
});

// The client of the web app, which reads its settings from NEXT_PUBLIC_ variables.
export const appClient = createPublicClient({
  transport: http(`https://rpc.example/rpc/${process.env.NEXT_PUBLIC_FUSION_API_KEY}`),
});

// New blocks as they come.
export const live = createPublicClient({ transport: webSocket(process.env.WSS_URL) });

// A local node for quick tries: a URL written out, and no multicall.
export const local = createPublicClient({
  transport: http("http://localhost:8545"),
  batch: { multicall: false },
});

// A setting the web app shows; it holds no key.
export const chainId = Number(process.env.NEXT_PUBLIC_CHAIN_ID);
