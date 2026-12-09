import { createPublicClient, http } from "viem";

export const a = createPublicClient({ transport: http(process.env.FUSION_RPC_URL) });
const url = import.meta.env.VITE_RPC_URL;
export const b = createPublicClient({ transport: http(url) });
export const c = createPublicClient({ transport: http(process.env["FUSION_URL"]!) });
