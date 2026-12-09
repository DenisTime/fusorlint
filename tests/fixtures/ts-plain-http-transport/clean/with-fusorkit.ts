import { createPublicClient, http } from "viem";
import { JsonRpcProvider } from "ethers";
import { fusionHttp } from "fusorkit";

export const a = createPublicClient({ transport: http(process.env.FUSION_RPC_URL) });
const url = import.meta.env.VITE_RPC_URL;
export const b = createPublicClient({ transport: http(url) });
export const p = new JsonRpcProvider(process.env.RPC_URL);
export const f = createPublicClient({
  transport: fusionHttp({ apiKey: process.env.FUSION_API_KEY! }),
});
