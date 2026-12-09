// No import of viem or ethers: these global names are someone else's.
export const a = http(process.env.FUSION_RPC_URL);
export const p = new JsonRpcProvider(process.env.RPC_URL);
